# Raw data: bytes

`bytes` hold raw data, such as a picture, a checksum or what a network sends. They are a row of numbers from 0 to 255, and can't be changed. For text, use [`str`](str.md).

> **Note:** this needs a version of Rat newer than 1.0.5. `rat --version` shows yours.

```python
data = b"GET /\x00\xff"
print(data, len(data), data[0], data[:3])
print("é".encode(), b"\xc3\xa9".decode())
```

```text
b'GET /\x00\xff' 7 71 b'GET'
b'\xc3\xa9' é
```

As in Python, `data[0]` is a number, and `data[:1]` is `bytes` again. A loop gives numbers too.

## Make bytes

| Expression | Gives |
|---|---|
| `b"abc\x00"` | written in the program; only ASCII letters, others as `\x..` |
| `"é".encode()` | a text as UTF-8; also `"latin-1"`, `"ascii"`, `"utf-16"`, and a second argument such as `"replace"` for letters that don't fit |
| `bytes([1, 2, 255])` | from numbers; `ValueError` if one is below 0 or above 255 |
| `bytes(5)` | five zeros |
| `bytes.fromhex("00 ff")` | from hexadecimal digits |
| `n.to_bytes(4, "big")` | an `int` in 4 bytes, the biggest part first; `"little"` for the smallest first, and `signed=True` for numbers below 0 |
| `open(path, "rb").read()` | a file, see [Files](file.md#files-that-arent-text) |

## Read bytes

### `decode(encoding: str = "utf-8", errors: str = "strict") -> str`

Gives the text. If the data isn't text of this encoding, it raises `UnicodeDecodeError`, which is a `ValueError`. With `errors="replace"`, it puts `�` there instead.

```python
try:
    print(b"caf\xe9".decode())
except UnicodeDecodeError as e:
    print(e)
print(b"caf\xe9".decode("latin-1"), b"caf\xe9".decode("utf-8", "replace"))
```

```text
'utf-8' codec can't decode byte 0xe9 in position 3: unexpected end of data
café caf�
```

### `hex(sep: str = "", bytes_per_sep: int = 1) -> str`

Two hexadecimal digits for each byte.

### `int.from_bytes(data: bytes, byteorder: str = "big", signed=False) -> int`

The opposite of `to_bytes`.

```python
size = (640).to_bytes(4, "big")
print(size, size.hex(), size.hex(" "), int.from_bytes(size, "big"))
```

```text
b'\x00\x00\x02\x80' 00000280 00 00 02 80 640
```

## Operators and methods

`+`, `*`, `in`, `==`, `<`, slices, `len`, `sum`, `min`, `max` and `sorted` work as in Python. `bytes` can be the keys of a dict.

These methods work like those of [`str`](str.md), with `bytes` as arguments: `count`, `endswith`, `find`, `index`, `isalnum`, `isalpha`, `isascii`, `isdigit`, `islower`, `isspace`, `isupper`, `join`, `ljust`, `lower`, `lstrip`, `partition`, `removeprefix`, `removesuffix`, `replace`, `rfind`, `rindex`, `rjust`, `rpartition`, `rsplit`, `rstrip`, `split`, `splitlines`, `startswith`, `strip` and `upper`.

```python
line = b"name=Ann;age=30\r\n"
for part in line.strip().split(b";"):
    key, value = part.split(b"=")
    print(key.decode(), value)
```

```text
name b'Ann'
age b'30'
```

`bytes` and `str` never mix: `b"a" + "b"` and `b"a" == "a"` are compile errors. Use `decode` or `encode` first.

## Not included

`bytearray`, `memoryview`, `struct`, `%` with `bytes`, and `int(b"12")` (write `int(b"12".decode())`). To change data often, use a `list[int]`, and `bytes(numbers)` at the end.

> **See also:** [`hashlib`](hashlib.md), [`base64`](base64.md) and [Files](file.md).
