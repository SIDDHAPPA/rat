# 3. Control flow

## `if`

```python
def grade(points: int) -> str:
    if points >= 90:
        return "A"
    elif points >= 70:
        return "B"
    else:
        return "C"


print(grade(95), grade(75), grade(10))
```

```text
A B C
```

## `for`

`for` goes over the items of a list, text, dict, set, range, file, generator, or an object with `__iter__`.

```python
for color in ["red", "green"]:
    print(color)

for i in range(3):
    print(i, end=" ")
for i in range(10, 0, -4):
    print(i, end=" ")
print()

for c in "abc":
    print(c, end=".")
print()

prices = {"tea": 2, "cake": 4}
for name in prices:
    print(name)
for name, price in prices.items():
    print(name, price)
```

```text
red
green
0 1 2 10 6 2 
a.b.c.
tea
cake
tea 2
cake 4
```

### Counting, pairing and turning around

```python
names = ["Ann", "Bob", "Cid"]
ages = [30, 25, 41]
for i, name in enumerate(names, start=1):
    print(i, name)
for name, age in zip(names, ages):
    print(name, age)
for name in reversed(names):
    print(name, end=" ")
print()
for i, (name, age) in enumerate(zip(names, ages)):
    print(i, name, age, end="; ")
print()
```

```text
1 Ann
2 Bob
3 Cid
Ann 30
Bob 25
Cid 41
Cid Bob Ann 
0 Ann 30; 1 Bob 25; 2 Cid 41; 
```

A loop goes over the items the list had when the loop started. Adding to the list inside the loop doesn't make the loop longer.

## `while`

```python
n = 27
steps = 0
while n != 1:
    n = n // 2 if n % 2 == 0 else 3 * n + 1
    steps += 1
print(steps)
```

```text
111
```

## `break`, `continue` and `else`

`break` leaves the loop and `continue` goes on with the next item. The `else` of a loop runs if the loop ended without `break`.

```python
def check(n: int) -> None:
    for d in range(2, n):
        if d > 2 and d % 2 == 0:
            continue
        if n % d == 0:
            print(f"{n} = {d} * {n // d}")
            break
    else:
        print(f"{n} is prime")


check(91)
check(13)
```

```text
91 = 7 * 13
13 is prime
```

## `with`

`with` makes sure that something is ended properly, also after an error. Files are the most common use:

```python
import os

with open("notes.txt", "w") as f:
    f.write("one\ntwo\n")

with open("notes.txt") as f:
    for line in f:
        print(line.strip())
os.remove("notes.txt")
```

```text
one
two
```

Your own classes work with `with` if they have `__enter__` and `__exit__`:

```python
class Section:
    name: str

    def __enter__(self) -> str:
        print(f"<{self.name}>")
        return self.name

    def __exit__(self):
        print(f"</{self.name}>")


with Section("main") as name:
    print("inside", name)
```

```text
<main>
inside main
</main>
```

## `match`

`match` compares a value with several patterns. See [Enums and `match`](08-enums-and-match.md).

## `pass`, `del` and `assert`

- `pass` does nothing, where a block needs a statement.
- `del xs[0]`, `del d["key"]` and `del xs[1:3]` remove items. In a function, `del x` ends the use of a variable: reading it after that is an error, until it gets a new value.
- `assert condition, "message"` raises `AssertionError` if the condition is false.

Next: [Functions](04-functions.md)
