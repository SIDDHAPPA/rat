# Text: str

A `str` is Unicode text. It can't be changed: each method gives a new text. For a first introduction, see [Text](../06-text.md) in the tutorial.

| | |
|---|---|
| **Find** | [`find`](#find) [`rfind`](#rfind) [`index`](#index) [`rindex`](#rindex) [`count`](#count) [`startswith`](#startswith) [`endswith`](#endswith) |
| **Split and join** | [`split`](#split) [`rsplit`](#rsplit) [`splitlines`](#splitlines) [`partition`](#partition) [`rpartition`](#rpartition) [`join`](#join) |
| **Change** | [`replace`](#replace) [`strip`](#strip) [`lstrip`](#lstrip) [`rstrip`](#rstrip) [`removeprefix`](#removeprefix) [`removesuffix`](#removesuffix) [`expandtabs`](#expandtabs) |
| **Letters** | [`upper`](#upper) [`lower`](#lower) [`title`](#title) [`capitalize`](#capitalize) [`swapcase`](#swapcase) [`casefold`](#casefold) |
| **Fill up** | [`ljust`](#ljust) [`rjust`](#rjust) [`center`](#center) [`zfill`](#zfill) |
| **As bytes** | [`encode`](#encode) |
| **Ask** | [`isdigit` and others](#asking-about-a-text) |

## Operators

| Expression | Gives |
|---|---|
| `s + t` | both texts, one after the other |
| `s * 3` | the text three times |
| `t in s` | is `t` somewhere in `s`? |
| `s[i]`, `s[-1]` | one character; `IndexError` if there is none |
| `s[a:b]`, `s[::-1]` | a part; the text backwards |
| `s == t`, `s < t` | comparing, letter by letter |

```python
s = "Hello"
print(s + "!", s * 2, "ell" in s, s[0], s[-1], s[1:3], s[::-1])
for letter in "abc":
    print(letter, end=" ")
print()
```

```text
Hello! HelloHello True H o el olleH
a b c 
```

## Find

### `find(sub: str, start: int = 0, end: int = None) -> int`

Gives the position of the first `sub`, or `-1` if there is none.

```python
print("banana".find("an"), "banana".find("an", 2), "banana".find("x"))
```

```text
1 3 -1
```

### `rfind(sub: str) -> int`

Gives the position of the last `sub`, or `-1`.

```python
print("banana".rfind("an"))
```

```text
3
```

### `index(sub: str) -> int`

Like `find`, but raises `ValueError` if there is none.

```python
try:
    print("banana".index("n"), "banana".index("x"))
except ValueError as e:
    print(e)
```

```text
substring not found
```

### `rindex(sub: str) -> int`

Like `rfind`, but raises `ValueError` if there is none.

### `count(sub: str) -> int`

Counts how often `sub` occurs, without overlaps.

```python
print("banana".count("a"), "aaaa".count("aa"))
```

```text
3 2
```

### `startswith(prefix: str) -> bool`

Does the text start with `prefix`? You can also give a tuple of texts.

```python
print("photo.png".startswith("photo"), "photo.png".startswith(("a", "p")))
```

```text
True True
```

### `endswith(suffix: str) -> bool`

Does the text end with `suffix`? You can also give a tuple of texts.

```python
print("photo.png".endswith(".png"), "photo.png".endswith((".jpg", ".gif")))
```

```text
True False
```

## Split and join

### `split(sep: str = None, maxsplit: int = -1) -> list[str]`

Cuts the text at each `sep`. Without `sep`, it cuts at spaces and line ends, and leaves out empty parts.

```python
print("a,b,,c".split(","), "  two  words ".split(), "k=v=w".split("=", 1))
```

```text
['a', 'b', '', 'c'] ['two', 'words'] ['k', 'v=w']
```

### `rsplit(sep: str = None, maxsplit: int = -1) -> list[str]`

Like `split`, but counts `maxsplit` from the end.

```python
print("a.b.c".rsplit(".", 1))
```

```text
['a.b', 'c']
```

### `splitlines() -> list[str]`

Cuts the text at line ends.

```python
print("one\ntwo\n".splitlines())
```

```text
['one', 'two']
```

### `partition(sep: str) -> tuple[str, str, str]`

Gives the part before the first `sep`, `sep` itself, and the part after it.

```python
name, _, value = "size=10=x".partition("=")
print(name, value, "none".partition("="))
```

```text
size 10=x ('none', '', '')
```

### `rpartition(sep: str) -> tuple[str, str, str]`

Like `partition`, but at the last `sep`.

```python
print("a/b/c.txt".rpartition("/"))
```

```text
('a/b', '/', 'c.txt')
```

### `join(items) -> str`

Joins texts, with this text between them. To join other values, turn them into text first.

```python
print(", ".join(["x", "y"]), "".join(["a", "b"]), "-".join(str(n) for n in [1, 2]))
```

```text
x, y ab 1-2
```

## Change

### `replace(old: str, new: str, count: int = -1) -> str`

Replaces every `old`, or only the first `count`.

```python
print("a-b-c".replace("-", "+"), "a-b-c".replace("-", "+", 1))
```

```text
a+b+c a+b-c
```

### `strip(chars: str = None) -> str`

Removes spaces and line ends at both ends, or the characters in `chars`.

```python
print("[" + "  hi \n".strip() + "]", "--hi--".strip("-"))
```

```text
[hi] hi
```

### `lstrip(chars: str = None) -> str`

Removes them only at the start.

### `rstrip(chars: str = None) -> str`

Removes them only at the end.

```python
print("[" + "  hi  ".lstrip() + "]", "[" + "  hi  ".rstrip() + "]", "3.500".rstrip("0"))
```

```text
[hi  ] [  hi] 3.5
```

### `removeprefix(prefix: str) -> str`

Removes `prefix` if the text starts with it.

### `removesuffix(suffix: str) -> str`

Removes `suffix` if the text ends with it.

```python
print("test_shop".removeprefix("test_"), "shop.rat".removesuffix(".rat"))
```

```text
shop shop
```

### `expandtabs(tabsize: int = 8) -> str`

Replaces tabs with spaces.

```python
print("a\tb".expandtabs(4))
```

```text
a   b
```

## Letters

### `upper() -> str`

### `lower() -> str`

### `title() -> str`

Every word starts with a capital letter.

### `capitalize() -> str`

Only the first letter is a capital.

### `swapcase() -> str`

Small letters become capitals, and the other way around.

### `casefold() -> str`

For comparing texts without looking at capitals. It also makes `ß` equal to `ss`.

```python
s = "hello World"
print(s.upper(), s.lower(), s.title(), s.capitalize(), s.swapcase(), sep=" | ")
print("Straße".casefold() == "STRASSE".casefold())
```

```text
HELLO WORLD | hello world | Hello World | Hello world | HELLO wORLD
True
```

## Fill up

### `ljust(width: int, fill: str = " ") -> str`

Adds spaces on the right until the text has `width` characters.

### `rjust(width: int, fill: str = " ") -> str`

Adds them on the left.

### `center(width: int, fill: str = " ") -> str`

Adds them on both sides.

### `zfill(width: int) -> str`

Adds zeros on the left, after a sign.

```python
print("ab".ljust(5, "."), "ab".rjust(5, "."), "ab".center(6, "*"), "-7".zfill(4))
```

```text
ab... ...ab **ab** -007
```

## As bytes

### `encode(encoding: str = "utf-8", errors: str = "strict") -> bytes`

Gives the text as [`bytes`](bytes.md), for a file, a checksum or a network. It needs a version of Rat newer than 1.0.5.

```python
print("né".encode(), len("né"), len("né".encode()))
```

```text
b'n\xc3\xa9' 2 3
```

## Asking about a text

Each of these gives a `bool`, and `False` for an empty text (except `isascii`).

| Method | Are all characters... |
|---|---|
| `isdigit()` `isdecimal()` `isnumeric()` | digits? |
| `isalpha()` | letters? |
| `isalnum()` | letters or digits? |
| `isspace()` | spaces, tabs or line ends? |
| `isupper()` `islower()` | capitals, or small letters? Other characters don't matter. |
| `istitle()` | in words that start with a capital? |
| `isascii()` | plain ASCII characters? |
| `isidentifier()` | fit for a name in a program? |

```python
print("12".isdigit(), "ab1".isalpha(), "ab1".isalnum(), "AB 1".isupper(), "x_1".isidentifier(), "é".isascii())
```

```text
True False True True True False
```

## Format

### `format(*values) -> str`

Puts values into the places marked with braces. [F-strings](../06-text.md#f-strings) do the same and are easier to read. The text must be written directly in front of `.format`.

```python
print("{} is {:.1f}".format("pi", 3.14159))
```

```text
pi is 3.1
```

> **See also:** [`re`](re.md) for patterns, [`textwrap`](textwrap.md) for long lines, and [Work with text](../guides/text.md).
