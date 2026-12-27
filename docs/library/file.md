# Files

`open(path, mode)` gives a `File`. Use it with `with`, so that it is closed at the end, also after an error.

| Mode | Meaning |
|---|---|
| `"r"` | read (the default); the file must exist |
| `"w"` | write, and replace what was there |
| `"a"` | add to the end |

`for line in f:` reads one line at a time, so it also works for files that are larger than the memory.

Files are text in UTF-8. Reading and writing `bytes` isn't supported yet.

```python
import os

with open("notes.txt", "w") as f:
    f.write("milk\n")
    print("bread", 2, file=f)

with open("notes.txt") as f:
    for line in f:
        print(line.rstrip())
os.remove("notes.txt")
```

```text
milk
bread 2
```

Each line still has its line end; `rstrip()` removes it.

## Read

### `read() -> str`

Gives everything that wasn't read yet.

### `readline() -> str`

Gives one line with its line end, or an empty text at the end of the file.

### `readlines() -> list[str]`

Gives all lines, with their line ends.

```python
from pathlib import Path

path = Path("letters.txt")
path.write_text("a\nb\nc\n")
with open("letters.txt") as f:
    print(repr(f.readline()), f.readlines(), repr(f.read()))
path.unlink()
```

```text
'a\n' ['b\n', 'c\n'] ''
```

## Write

### `write(text: str) -> int`

Writes a text, without adding a line end. Gives the number of characters.

### `writelines(lines: list[str]) -> None`

Writes several texts, without adding line ends.

### `flush() -> None`

Sends everything to the file now. Closing does this too.

### `close() -> None`

Closes the file. With `with`, you don't need it.

## Errors

| Exception | When |
|---|---|
| `FileNotFoundError` | there is no such file or folder |
| `PermissionError` | you may not read or write it |
| `IsADirectoryError` | it is a folder |

All of them are `OSError`s.

```python
try:
    with open("missing.txt") as f:
        print(f.read())
except FileNotFoundError:
    print("no such file")
```

```text
no such file
```

> **See also:** [Read and write files](../guides/files.md), [`pathlib`](pathlib.md), [`json`](json.md) and [`csv`](csv.md).
