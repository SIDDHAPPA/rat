# 11. Modules and files

## Using another file

A `.rat` file can use the functions, classes and constants of another one. Save this as `geometry.rat`:

```python
# file: geometry.rat
PI = 3.14159


class Circle:
    radius: float

    def area(self) -> float:
        return PI * self.radius ** 2


def double(x: float) -> float:
    return x * 2
```

Then use it from a file in the same folder:

```python
import geometry
from geometry import PI, Circle
import geometry as geo

print(geometry.double(2.0), PI)
print(f"{Circle(1.0).area():.2f}", geo.double(1.5))
```

```text
4.0 3.14159
3.14 3.0
```

For files in folders, use dots: `import shapes.round` or `from shapes import round` reads `shapes/round.rat`.

An imported file can only contain functions, classes, imports and constants. A block after `if __name__ == "__main__":` is left out when the file is imported, so a file can be both a module and a program.

An `import` can also stand inside a function. Its name then can't be something else in the rest of the file.

The [standard library](14-standard-library.md) is imported in the same way: `import math`, `from random import randint`. So are [packages](guides/packages.md) of other people and [packages of Python](guides/python-packages.md).

## Reading and writing files

```python
import os

with open("list.txt", "w") as f:
    f.write("tea\n")
    f.writelines(["milk\n", "bread\n"])

with open("list.txt", "a") as f:
    print("eggs", file=f)

with open("list.txt") as f:
    text = f.read()
print(len(text), text.split())

with open("list.txt") as f:
    for number, line in enumerate(f, start=1):
        print(number, line.rstrip())

os.remove("list.txt")
```

```text
20 ['tea', 'milk', 'bread', 'eggs']
1 tea
2 milk
3 bread
4 eggs
```

| Mode | Meaning |
|---|---|
| `"r"` | read (the default) |
| `"w"` | write, replacing what was there |
| `"a"` | add to the end |

A `File` has `read()`, `readline()`, `readlines()`, `write(text)`, `writelines(texts)`, `flush()` and `close()`. After `with`, the file is closed for you. Files are text in UTF-8. For a picture or other data, add a `b` to the mode, such as `"rb"`: see [Files that aren't text](library/file.md#files-that-arent-text).

## Missing files

```python
try:
    with open("nothing.txt") as f:
        print(f.read())
except FileNotFoundError as e:
    print(e)
```

```text
[Errno 2] No such file or directory: 'nothing.txt'
```

## Paths and folders

```python
from pathlib import Path

folder = Path("reports")
folder.mkdir(exist_ok=True)
file = folder / "may.txt"
file.write_text("all good")
print(file, file.name, file.stem, file.suffix, file.exists())
print(file.read_text(), [p.name for p in folder.iterdir()])
file.unlink()
folder.rmdir()
```

```text
reports/may.txt may.txt may .txt True
all good ['may.txt']
```

Next: [Threads and `async`](12-concurrency.md)
