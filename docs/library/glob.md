# glob

### `glob(pattern: str, recursive: bool = False) -> list[str]`

The files whose path fits a pattern, in no fixed order.

| In a pattern | Stands for |
|---|---|
| `*` | any characters in one name |
| `?` | one character |
| `[abc]` | one of these characters |
| `**` | any number of folders, with `recursive=True` |

```python
import glob
import os

os.makedirs("glob_example/deep", exist_ok=True)
for name in ["a.txt", "b.txt", "c.md", "deep/d.txt"]:
    os.write_text("glob_example/" + name, "")

print(sorted(glob.glob("glob_example/*.txt")))
print(sorted(glob.glob("glob_example/**/*.txt", recursive=True)))

for name in ["a.txt", "b.txt", "c.md", "deep/d.txt"]:
    os.remove("glob_example/" + name)
os.rmdir("glob_example/deep")
os.rmdir("glob_example")
```

```text
['glob_example/a.txt', 'glob_example/b.txt']
['glob_example/a.txt', 'glob_example/b.txt', 'glob_example/deep/d.txt']
```

Sort the result if the order matters. Names that start with a dot are only found by patterns that start with a dot, such as `.*`.
