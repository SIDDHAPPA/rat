# Move from Python

Most simple Python programs need only a few changes. This page goes through one, step by step.

## 1. Start with the Python program

Save your program with the ending `.rat`, and check it. `rat check` finds the places to change, without running anything.

```python
# file: scores.rat
def average(scores):
    return sum(scores) / len(scores)


results = {"ann": [7, 9], "bob": [6]}
for name in results:
    print(name, average(results[name]))
```

```text
error: parameter `scores` needs a type, e.g. `scores: int`
  --> scores.rat:2:13
   |
 2 | def average(scores):
   |             ^^^^^^
```

## 2. Add types to functions

Parameters need a type. The types inside of functions, and what a function returns, are found by Rat. Writing the return type anyway makes errors easier to understand.

```python
def average(scores: list[int]) -> float:
    return sum(scores) / len(scores)


results = {"ann": [7, 9], "bob": [6]}
for name in results:
    print(name, average(results[name]))
```

```text
ann 8.0
bob 6.0
```

| Python | Rat |
|---|---|
| `def f(x):` | `def f(x: int):` |
| `def f(x=None):` | `def f(x: int \| None = None):` |
| `xs = []` that is never filled | `xs: list[int] = []` |
| a list with numbers and texts | `list[int \| str]`, or better a class |
| a dict with different kinds of values | a class with fields |

## 3. Turn mixed dicts into classes

Python programs often use a dict as a record. In Rat, a class is shorter to use, and typing mistakes are found before the program runs:

```python
class Person:
    name: str
    age: int


people = [Person("Ann", 31), Person("Bob", 25)]
for p in sorted(people, key=lambda p: p.age):
    print(p.name, p.age)
```

```text
Bob 25
Ann 31
```

## 4. Check for None

If something can be `None`, Rat wants you to check it before you use it:

```python
def find(names: list[str], start: str) -> str | None:
    for name in names:
        if name.startswith(start):
            return name
    return None


found = find(["Ann", "Bob"], "B")
if found is not None:
    print(found.upper())
```

```text
BOB
```

## 5. Look at two names for one list

In Python, `b = a` gives a list a second name. In Rat, `b` is a copy. Where your program would notice, Rat shows an error, and you choose: use one name, or write `.copy()`. See [Two names for one object](../15-differences-from-python.md#two-names-for-one-object).

## 6. Replace what Rat doesn't have

| Python | In Rat |
|---|---|
| `threading`, `multiprocessing` | [`spawn` and `Mutex`](../library/threads.md) |
| `argparse` | [`sys.argv`](command-line.md) |
| `requests`, `urllib.request` | [`requests`](../library/requests.md) |
| `numpy` | [`numpy`](../library/numpy.md), without Python |
| other packages | `rat add --python pandas`; see [Use Python packages](python-packages.md) |
| numbers beyond 64 bits | `float`, or `pow(a, b, mod)` |
| several base classes | one base class, and [protocols](../09-types.md) |

## 7. Compare the results

Run both programs with the same input, and compare what they print:

```bash
python3 scores.py > python.txt
rat run scores.rat > rat.txt
diff python.txt rat.txt
```

`diff` shows nothing if both are the same. Sets can come in another order: Rat sorts them. If something else is different and isn't in the [list of differences](../15-differences-from-python.md), please [report it](https://github.com/SIDDHAPPA/rat/issues).
