# Files

`open(path, mode)` gives a `File`. Use it with `with`, so that it is closed at the end, also after an error.

| Mode | Meaning |
|---|---|
| `"r"` | read (the default); the file must exist |
| `"w"` | write, and replace what was there |
| `"a"` | add to the end |

`for line in f:` reads one line at a time, so it also works for files that are larger than the memory.

Files are text in UTF-8. With a `b` in the mode, they hold any data: see [below](#files-that-arent-text).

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

## Files that aren't text

> **Note:** this needs a version of Rat newer than 1.0.5. `rat --version` shows yours.

With `"rb"`, `"wb"` or `"ab"`, `open` gives a file of [`bytes`](bytes.md), for pictures and other data. `read`, `readline`, `readlines`, `write` and loops work the same, with `bytes`. `"r+b"` reads and writes. `mode` has to be written as a text, as it decides the type.

| | |
|---|---|
| `read(n)` | up to `n` bytes; `b""` at the end |
| `seek(n)` | go to byte `n`; `seek(n, 1)` counts from here, `seek(n, 2)` from the end |
| `tell()` | the position |

```python
import os

with open("pixel.bin", "wb") as f:
    f.write(b"\x89PNG" + bytes([0, 255]))
with open("pixel.bin", "rb") as f:
    print(f.read(4), f.tell(), f.read())
    f.seek(1)
    while chunk := f.read(2):
        print(chunk.hex())
os.remove("pixel.bin")
```

```text
b'\x89PNG' 4 b'\x00\xff'
504e
4700
ff
```

The type for a parameter is `BinaryIO`, from `typing`. For a whole file, [`Path`](pathlib.md) has `read_bytes()` and `write_bytes(data)`.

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
