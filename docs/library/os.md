# os

Files, folders and the environment of the program. For paths, [`pathlib`](pathlib.md) is often easier.

```python
import os

os.makedirs("out/2024", exist_ok=True)
os.write_text("out/2024/a.txt", "hello")
print(os.listdir("out/2024"), os.read_text("out/2024/a.txt"))
os.remove("out/2024/a.txt")
os.rmdir("out/2024")
os.rmdir("out")
```

```text
['a.txt'] hello
```

## Environment

### `getenv(name: str, default: str = None) -> str | None`

The value of an environment variable, or `default`.

### `environ`

All environment variables, as a dict.

```python
import os

print(os.getenv("NO_SUCH_NAME", "not set"), "PATH" in os.environ)
```

```text
not set True
```

### `getpid() -> int`

The number of this process.

### `urandom(size: int) -> bytes`

Gives so many random [`bytes`](bytes.md) that nobody can guess, for keys and passwords. It needs a version of Rat newer than 1.0.5.

### `cpu_count() -> int`

The number of processor cores.

## Files

### `read_text(path: str) -> str`

### `write_text(path: str, text: str) -> None`

Read or write a whole file. Only Rat has these two; in Python, use `pathlib`.

### `remove(path: str) -> None`

### `unlink(path: str) -> None`

Delete a file.

### `rename(src: str, dst: str) -> None`

### `replace(src: str, dst: str) -> None`

Give a file another name or place. A file that is already there is replaced.

## Folders

### `getcwd() -> str`

The current folder.

### `chdir(path: str) -> None`

Changes the current folder.

### `listdir(path: str = ".") -> list[str]`

The names of everything in a folder, in no fixed order.

### `mkdir(path: str) -> None`

Makes a folder.

### `makedirs(path: str, exist_ok: bool = False) -> None`

Makes a folder and the ones above it.

### `rmdir(path: str) -> None`

Deletes an empty folder.

### `walk(top: str) -> Iterator[tuple[str, list[str], list[str]]]`

Goes through a folder and all folders below. For each one it gives its path, the folders in it, and the files in it.

```python
import os

os.makedirs("walk_example/inner", exist_ok=True)
os.write_text("walk_example/inner/note.txt", "")
for path, folders, files in os.walk("walk_example"):
    print(path, folders, files)
os.remove("walk_example/inner/note.txt")
os.rmdir("walk_example/inner")
os.rmdir("walk_example")
```

```text
walk_example ['inner'] []
walk_example/inner [] ['note.txt']
```

## Constants

| Name | Mac and Linux | Windows |
|---|---|---|
| `os.sep` | `"/"` | `"\\"` |
| `os.linesep`, the line end | `"\n"` | `"\r\n"` |
| `os.name` | `"posix"` | `"nt"` |

> **See also:** [`os.path`](os-path.md) for paths as text.
