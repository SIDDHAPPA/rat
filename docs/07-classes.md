# 7. Classes

## Fields and methods

List the fields with their types. Rat makes a constructor that takes them in order or by name.

```python
class Account:
    owner: str
    balance: int = 0

    def deposit(self, amount: int) -> None:
        self.balance += amount

    def describe(self) -> str:
        return f"{self.owner}: {self.balance}"


a = Account("Ann")
b = Account("Bob", balance=50)
a.deposit(20)
print(a.describe(), b.describe())
```

```text
Ann: 20 Bob: 50
```

## `__init__`

Write your own constructor if making an object takes more than storing its fields. Fields are found from `self.x = ...` in it.

```python
class Temperature:
    def __init__(self, text: str) -> None:
        self.degrees = float(text[:-1])
        self.unit = text[-1]


t = Temperature("21.5C")
print(t.degrees, t.unit)
```

```text
21.5 C
```

Give an empty list or dict its type: `self.items: list[str] = []`.

## Special methods

These methods connect a class to the language:

| Methods | Used by |
|---|---|
| `__str__`, `__repr__`, `__format__` | `print`, `str`, `repr`, f-strings |
| `__eq__`, `__lt__`, `__le__`, `__gt__`, `__ge__`, `__ne__` | comparing and sorting |
| `__hash__` | dict keys and set items |
| `__add__`, `__sub__`, `__mul__`, `__truediv__`, `__floordiv__`, `__mod__`, `__pow__`, `__neg__` | operators |
| `__radd__`, `__rmul__`, ... | operators with the object on the right |
| `__iadd__`, ... | `+=` and the like; must end with `return self` |
| `__len__`, `__bool__` | `len`, `if` |
| `__getitem__`, `__setitem__`, `__contains__` | `obj[i]`, `obj[i] = v`, `x in obj` |
| `__iter__`, `__next__` | `for` |
| `__call__` | `obj(...)` |
| `__enter__`, `__exit__` | `with` |

```python
class Vector:
    x: float
    y: float

    def __add__(self, other: Vector) -> Vector:
        return Vector(self.x + other.x, self.y + other.y)

    def __mul__(self, k: float) -> Vector:
        return Vector(self.x * k, self.y * k)

    def __eq__(self, other: Vector) -> bool:
        return self.x == other.x and self.y == other.y

    def __str__(self) -> str:
        return f"({self.x}, {self.y})"


v = Vector(1.0, 2.0) + Vector(3.0, 4.0) * 2.0
print(v, v == Vector(7.0, 10.0))
```

```text
(7.0, 10.0) True
```

```python
class Playlist:
    songs: list[str]

    def __len__(self) -> int:
        return len(self.songs)

    def __getitem__(self, i: int) -> str:
        return self.songs[i]

    def __contains__(self, song: str) -> bool:
        return song in self.songs

    def __iter__(self) -> Iterator[str]:
        for s in self.songs:
            yield s


p = Playlist(["Intro", "Blue"])
print(len(p), p[1], "Blue" in p)
for song in p:
    print(song)
```

```text
2 Blue True
Intro
Blue
```

## Properties

A property is a method that looks like a field. A setter runs when it gets a value.

```python
class Room:
    def __init__(self, celsius: float) -> None:
        self._celsius = celsius

    @property
    def celsius(self) -> float:
        return self._celsius

    @celsius.setter
    def celsius(self, value: float) -> None:
        if value < -273.15:
            raise ValueError("too cold")
        self._celsius = value

    @property
    def fahrenheit(self) -> float:
        return self._celsius * 9 / 5 + 32


r = Room(20.0)
r.celsius = 25.0
print(r.celsius, r.fahrenheit)
```

```text
25.0 77.0
```

## Class variables, static and class methods

A value without a type in the class belongs to the class. Change it through the class.

```python
class Ticket:
    count = 0

    def __init__(self, title: str) -> None:
        Ticket.count += 1
        self.id = Ticket.count
        self.title = title

    @staticmethod
    def is_valid(title: str) -> bool:
        return title != ""

    @classmethod
    def urgent(cls, title: str) -> Ticket:
        return cls("URGENT: " + title)


a = Ticket("Printer")
b = Ticket.urgent("Server")
print(b.id, b.title, Ticket.count, Ticket.is_valid(""))
```

```text
2 URGENT: Server 2 False
```

| In the class | Means |
|---|---|
| `x: int` | a field that the constructor needs |
| `x: int = 5` | a field with a default value |
| `x = 5` or `x: ClassVar[int] = 5` | a class variable |

## Inheritance

A method of the subclass replaces the one of the base class, and `super()` calls the original.

```python
class Animal:
    def __init__(self, name: str) -> None:
        self.name = name

    def sound(self) -> str:
        return "..."

    def speak(self) -> str:
        return f"{self.name} says {self.sound()}"


class Dog(Animal):
    def sound(self) -> str:
        return "woof"


class Puppy(Dog):
    def __init__(self, name: str, weeks: int) -> None:
        super().__init__(name)
        self.weeks = weeks

    def sound(self) -> str:
        return super().sound() + " (squeaky)"


animals: list[Animal] = [Animal("Cat"), Dog("Rex"), Puppy("Bo", 9)]
for a in animals:
    print(a.speak(), isinstance(a, Dog))
    if isinstance(a, Puppy):
        print("  weeks:", a.weeks)
```

```text
Cat says ... False
Rex says woof True
Bo says woof (squeaky) True
  weeks: 9
```

After `isinstance(a, Puppy)`, `a` can be used as a `Puppy`.

### Abstract classes

A class with `@abstractmethod` can't be created itself. Its subclasses have to define these methods.

```python
from abc import ABC, abstractmethod


class Shape(ABC):
    @abstractmethod
    def area(self) -> float:
        pass


class Square(Shape):
    side: float

    def area(self) -> float:
        return self.side ** 2


shapes: list[Shape] = [Square(2.0), Square(3.0)]
print(sum([s.area() for s in shapes]))
```

```text
13.0
```

### Several base classes

A class can have more than one base class. As in Python, a method is looked for in the class itself, then in its base classes from left to right, and `super()` goes on to the next one in that order. This needs Rat 1.1.0 or newer.

```python
class Animal:
    def __init__(self, name: str) -> None:
        self.name = name

    def moves(self) -> list[str]:
        return []


class Walker(Animal):
    def moves(self) -> list[str]:
        return ["walk"] + super().moves()


class Swimmer(Animal):
    def moves(self) -> list[str]:
        return ["swim"] + super().moves()


class Duck(Walker, Swimmer):
    pass


def race(s: Swimmer) -> None:
    print(s.name, "swims")


d = Duck("Don")
print(d.moves(), isinstance(d, Walker), isinstance(d, Swimmer))
race(d)
```

```text
['walk', 'swim'] True True
Don swims
```

## Dataclasses

`@dataclass` adds `==` and a readable text. `frozen=True` makes objects that can't be changed and can be dict keys, and `order=True` adds `<` and the like.

```python
from dataclasses import dataclass, field, replace


@dataclass
class Order:
    id: int
    items: list[str] = field(default_factory=list)


@dataclass(frozen=True, order=True)
class Point:
    x: int
    y: int


o = Order(1)
o.items.append("tea")
print(o, o == Order(1, ["tea"]))
names = {Point(0, 0): "origin"}
print(names[Point(0, 0)], Point(1, 2) < Point(1, 3), replace(Point(1, 2), y=9))
```

```text
Order(id=1, items=['tea']) True
origin True Point(x=1, y=9)
```

## Linked lists and trees

A class can contain objects of the same class. Such objects are shared, not copied, so a loop can walk through them and change them.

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


def keys(node: Node | None) -> list[int]:
    if node is None:
        return []
    return keys(node.left) + [node.key] + keys(node.right)


root: Node | None = None
for k in [5, 2, 8, 1]:
    root = insert(root, k)
print(keys(root))

cur = root
while cur is not None and cur.left is not None:
    cur = cur.left
print("smallest:", cur.key if cur else 0)
```

```text
[1, 2, 5, 8]
smallest: 1
```

## Limits

- No class inside another class.
- Names of fields and methods are defined once, and a subclass can't declare a field again.
- Classes inside functions work, but their methods can't use the variables of the function.

Next: [Enums and `match`](08-enums-and-match.md)
