# os.path

Paths as text. Import it with `import os`.

```python
import os

path = os.path.join("logs", "2024", "app.txt")
print(path, os.path.basename(path), os.path.dirname(path), os.path.splitext(path))
```

```text
logs/2024/app.txt app.txt logs/2024 ('logs/2024/app', '.txt')
```

On Windows, the functions put `\` between the parts and know drives such as `C:`, as in Python. You can still write `/` in your programs.

## Parts

### `join(a: str, *parts: str) -> str`

Puts `/` between the parts. A part that starts with `/` starts the path anew.

### `split(path: str) -> tuple[str, str]`

The folder and the name.

### `basename(path: str) -> str`

### `dirname(path: str) -> str`

Only the name, or only the folder.

### `splitext(path: str) -> tuple[str, str]`

The path without its ending, and the ending with its point.

## Ask

### `exists(path: str) -> bool`

### `isfile(path: str) -> bool`

### `isdir(path: str) -> bool`

Is there something, and is it a file or a folder?

### `isabs(path: str) -> bool`

Does the path start at the root, `/`?

### `getsize(path: str) -> int`

The size of a file in bytes.

### `getmtime(path: str) -> float`

When the file was last changed, in seconds since 1970.

## Change

### `normpath(path: str) -> str`

Removes `.`, `..` and double `/`.

### `abspath(path: str) -> str`

The path from the root.

### `realpath(path: str) -> str`

The same, and follows links.

### `relpath(path: str, start: str = ".") -> str`

The path as seen from another folder.

### `expanduser(path: str) -> str`

Replaces `~` at the start with your home folder.

```python
import os

print(os.path.normpath("a/./b/../c"), os.path.relpath("a/b", "a/c"), os.path.isabs("/tmp"), os.path.exists("nothing"))
print(os.path.join("a", "/b"), os.path.split("a/b.txt"))
```

```text
a/c ../b True False
/b ('a', 'b.txt')
```
