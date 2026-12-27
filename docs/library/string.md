# string

Ready-made groups of characters.

| Name | Value |
|---|---|
| `string.ascii_lowercase` | `abcdefghijklmnopqrstuvwxyz` |
| `string.ascii_uppercase` | `ABCDEFGHIJKLMNOPQRSTUVWXYZ` |
| `string.ascii_letters` | both of these |
| `string.digits` | `0123456789` |
| `string.hexdigits` | `0123456789abcdefABCDEF` |
| `string.octdigits` | `01234567` |
| `string.punctuation` | `!`, `"`, `#`, `$` and the other ASCII signs |

```python
import string


def shift(text: str, by: int) -> str:
    letters = string.ascii_lowercase
    return "".join(letters[(letters.index(c) + by) % 26] if c in letters else c for c in text)


print(shift("hello, world", 3), shift("khoor, zruog", -3))
print("".join(c for c in "Wait... what?!" if c not in string.punctuation))
```

```text
khoor, zruog hello, world
Wait what
```

The methods of a text, such as `upper` and `split`, are in [`str`](str.md).
