# pathlib

Paths of files and folders as objects. This is the most comfortable way to work with files.

```python
from pathlib import Path

folder = Path("reports")
folder.mkdir(exist_ok=True)
file = folder / "may.txt"
file.write_text("all good\n")
print(file, file.exists(), file.read_text().strip())
for path in folder.glob("*.txt"):
    print(path.name)
file.unlink()
folder.rmdir()
```

```text
reports/may.txt True all good
may.txt
```

On Windows, paths are shown with `\`, as in Python: `reports\may.txt`. You can still write `/` in your programs.

## Make a path

### `Path(*parts: str)`

A path from one or more parts. The file doesn't have to exist.

### `Path.cwd() -> Path`

The current folder.

### `Path.home() -> Path`

Your home folder.

### `path / "name"`

A path inside of this one. `path.joinpath("a", "b")` adds several parts.

## Parts of a path

These are fields, without brackets.

| Field | For `Path("docs/guide.tar.gz")` |
|---|---|
| `name` | `guide.tar.gz` |
| `stem` | `guide.tar` |
| `suffix` | `.gz` |
| `parent` | `Path("docs")` |
| `parents` | a list with `docs` and `.` |
| `parts` | `["docs", "guide.tar.gz"]`, a list; in Python a tuple |

### `Path.with_name(name: str) -> Path`

### `Path.with_suffix(suffix: str) -> Path`

The same path with another name or ending.

### `Path.relative_to(other: str) -> Path`

The path as seen from `other`. Raises `ValueError` if it isn't inside of it.

### `Path.is_absolute() -> bool`

Does the path start at the root, `/`?

### `Path.match(pattern: str) -> bool`

Does the path fit a pattern such as `"*.txt"`?

### `Path.as_posix() -> str`

The path as text, the same as `str(path)`.

```python
from pathlib import Path

p = Path("docs") / "guide.tar.gz"
print(p.name, p.stem, p.suffix, p.parent, p.parts)
print(p.with_suffix(".zip"), p.with_name("index.md"), p.match("*.gz"), Path("a/b/c").relative_to("a"))
```

```text
guide.tar.gz guide.tar .gz docs ['docs', 'guide.tar.gz']
docs/guide.tar.zip docs/index.md True b/c
```

## Ask

### `Path.exists() -> bool`

### `Path.is_file() -> bool`

### `Path.is_dir() -> bool`

Is there something at this path, and is it a file or a folder?

### `Path.resolve() -> Path`

### `Path.absolute() -> Path`

The path from the root. `resolve` also follows links and removes `..`.

### `Path.expanduser() -> Path`

Replaces `~` at the start with your home folder.

## Files

### `Path.read_text() -> str`

The whole file as text.

### `Path.write_text(text: str) -> int`

Writes a text, and replaces what was there.

### `Path.read_bytes() -> bytes`

### `Path.write_bytes(data: bytes) -> int`

The same for data that isn't text, as [`bytes`](bytes.md). They need a version of Rat newer than 1.0.5.

### `Path.open(mode: str = "r") -> File`

Opens the file, like [`open`](file.md).

### `Path.touch() -> None`

Makes an empty file if there is none.

### `Path.rename(target: str) -> Path`

Gives the file another name or place.

### `Path.unlink(missing_ok: bool = False) -> None`

Deletes a file. Without `missing_ok=True`, it raises `FileNotFoundError` if there is none.

## Folders

### `Path.mkdir(parents: bool = False, exist_ok: bool = False) -> None`

Makes a folder. `parents=True` also makes the folders above it. Without `exist_ok=True`, it raises `FileExistsError` if there is one.

### `Path.rmdir() -> None`

Deletes a folder, which has to be empty.

### `Path.iterdir() -> list[Path]`

What is in the folder, in no fixed order.

### `Path.glob(pattern: str) -> list[Path]`

Files in the folder that fit a pattern, such as `"*.txt"`.

### `Path.rglob(pattern: str) -> list[Path]`

The same, also in all folders below.

```python
from pathlib import Path

root = Path("shop_example")
(root / "old").mkdir(parents=True, exist_ok=True)
(root / "a.txt").write_text("A")
(root / "old" / "b.txt").write_text("B")
print(sorted(str(p) for p in root.rglob("*.txt")), sorted(p.name for p in root.iterdir()))
(root / "a.txt").rename("shop_example/c.txt")
print((root / "a.txt").exists(), (root / "c.txt").is_file())
(root / "c.txt").unlink()
(root / "old" / "b.txt").unlink()
(root / "old").rmdir()
root.rmdir()
```

```text
['shop_example/a.txt', 'shop_example/old/b.txt'] ['a.txt', 'old']
False True
```
