# sys

The program itself: its arguments, its standard files, and how it ends.

### `argv`

The arguments from the command line, as a `list[str]`. `argv[0]` is the program. For `rat run greet.rat Ann`, `argv[1]` is `"Ann"`.

```python
import sys

if len(sys.argv) != 2:
    print("usage: greet NAME", file=sys.stderr)
    sys.exit(2)
print("Hello", sys.argv[1])
```

### `exit(status: int = 0)`

Ends the program. The status `0` means that all went well, any other number that something didn't. `finally` blocks still run.

### `stdin`

### `stdout`

### `stderr`

The standard files: input, output, and output for errors. A loop goes through the lines of the input:

```python
import sys

total = 0
for line in sys.stdin:
    total += int(line)
print(total)
```

```python
import sys

print("a problem", file=sys.stderr)
sys.stdout.write("written\n")
```

```text
a problem
written
```

### `stdout.buffer`

Writes [`bytes`](bytes.md) as they are: `sys.stdout.buffer.write(data)`. It needs a version of Rat newer than 1.0.5.

## Others

| Name | Value |
|---|---|
| `sys.platform` | `"darwin"` on a Mac, `"linux"` on Linux, `"win32"` on Windows |
| `sys.maxsize` | the largest `int`, 9223372036854775807 |
| `sys.byteorder` | `"little"` |
| `sys.getrecursionlimit()` | how deep functions can call each other, about |
| `sys.setrecursionlimit(n)` | accepted, but has no effect; Rat uses a large stack |

> **See also:** [Write a command-line program](../guides/command-line.md).
