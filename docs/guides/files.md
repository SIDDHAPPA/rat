# Read and write files

## Read a whole file

```python
from pathlib import Path

path = Path("poem.txt")
path.write_text("Roses are red\nViolets are blue\n")

text = path.read_text()
print(len(text), "characters,", len(text.splitlines()), "lines")
path.unlink()
```

```text
31 characters, 2 lines
```

## Go through the lines

```python
import os
from pathlib import Path

Path("numbers.txt").write_text("10\n\n20\n30\n")

total = 0
with open("numbers.txt") as f:
    for line in f:
        line = line.strip()
        if line:
            total += int(line)
print(total)
os.remove("numbers.txt")
```

```text
60
```

`strip()` removes the line end. The `if` skips empty lines.

## Write a file

`"w"` starts a new file and `"a"` adds to the end:

```python
import os

with open("log.txt", "w") as f:
    print("first line", file=f)
with open("log.txt", "a") as f:
    f.write("second line\n")
with open("log.txt") as f:
    print(f.read(), end="")
os.remove("log.txt")
```

```text
first line
second line
```

## Handle a missing file

```python
from pathlib import Path


def load(name: str, default: str) -> str:
    try:
        return Path(name).read_text()
    except FileNotFoundError:
        return default


print(load("no-such-file.txt", "nothing yet"))
```

```text
nothing yet
```

This is safer than asking `exists()` first, as the file could disappear in between.

## Find files

```python
from pathlib import Path

root = Path("find_example")
(root / "deep").mkdir(parents=True, exist_ok=True)
(root / "a.txt").write_text("12345")
(root / "deep" / "b.txt").write_text("123")

for path in sorted(root.rglob("*.txt"), key=str):
    print(path, len(path.read_text()))

(root / "a.txt").unlink()
(root / "deep" / "b.txt").unlink()
(root / "deep").rmdir()
root.rmdir()
```

```text
find_example/a.txt 5
find_example/deep/b.txt 3
```

`glob` looks in one folder, and `rglob` also in all folders below.

## Replace a file safely

If a program is stopped while it writes, the file is left half done. Write to a second file, and then give it the name of the first:

```python
import os
from pathlib import Path


def save(name: str, text: str) -> None:
    Path(name + ".new").write_text(text)
    os.replace(name + ".new", name)


save("data.txt", "important")
print(Path("data.txt").read_text())
os.remove("data.txt")
```

```text
important
```

Everything about these functions: [Files](../library/file.md), [`pathlib`](../library/pathlib.md), [`os`](../library/os.md).
