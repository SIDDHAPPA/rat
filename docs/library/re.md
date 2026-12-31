# re

Finds and replaces text with patterns, called regular expressions.

```python
import re

log = "2024-05-01 error disk full"
m = re.search(r"(\d+)-(\d+)-(\d+) (\w+)", log)
if m:
    print(m.group(1), m.group(4), m.span())
print(re.findall(r"\d+", "3 cats, 12 dogs"))
```

```text
2024 error (0, 16)
['3', '12']
```

Write patterns as raw text, with an `r` in front: `r"\d+"`. Then a backslash is just a backslash. Where a function takes a pattern, it can also be one from `re.compile`.

## Patterns

| Pattern | Matches |
|---|---|
| `.` | any character, except a line end |
| `\d` `\w` `\s` | a digit; a letter, digit or `_`; a space, tab or line end |
| `\D` `\W` `\S` | the opposite |
| `[abc]` `[a-z]` `[^0-9]` | one of these characters; or none of these |
| `a*` `a+` `a?` | any number; at least one; one or none |
| `a{3}` `a{2,4}` | exactly 3; from 2 to 4 |
| `a*?` `a+?` | as few as possible |
| `a\|b` | `a` or `b` |
| `^` `$` | the start and the end |
| `\b` | the edge of a word |
| `(...)` | a group, to get out later |
| `(?P<name>...)` | a group with a name |
| `(?:...)` | a group that isn't kept |
| `(?=...)` `(?!...)` | followed, or not followed, by |

For a character that has a meaning, put a backslash in front: `\.`.

## Search

### `search(pattern: str, string: str, flags: int = 0) -> Match | None`

Finds the first place where the pattern matches. Gives `None` if there is none, so check that first.

### `match(pattern: str, string: str, flags: int = 0) -> Match | None`

Only looks at the start of the text.

### `fullmatch(pattern: str, string: str, flags: int = 0) -> Match | None`

The whole text has to match. Use this to check input.

```python
import re

print(re.search(r"b", "abc") is not None, re.match(r"b", "abc") is not None)
for text in ["12:30", "12:30pm"]:
    print(text, re.fullmatch(r"\d\d:\d\d", text) is not None)
```

```text
True False
12:30 True
12:30pm False
```

### `findall(pattern: str, string: str, flags: int = 0) -> list[str]`

All matches as text. With one group it gives that group, and with several groups a list of tuples.

### `finditer(pattern: str, string: str, flags: int = 0) -> list[Match]`

All matches, with their groups and positions.

```python
import re

text = "tea=2, cake=4"
print(re.findall(r"\w+=\d", text), re.findall(r"(\w+)=(\d)", text))
for m in re.finditer(r"(?P<name>\w+)=(?P<n>\d)", text):
    print(m.group("name"), int(m.group("n")) * 10, m.start())
```

```text
['tea=2', 'cake=4'] [('tea', '2'), ('cake', '4')]
tea 20 0
cake 40 7
```

## Replace and split

### `sub(pattern: str, repl, string: str, count: int = 0, flags: int = 0) -> str`

Replaces every match, or only the first `count`. In `repl`, `\1` stands for the first group and `\g<name>` for a named one. `repl` can also be a function that gets the match and gives a text.

### `subn(pattern: str, repl: str, string: str, count: int = 0, flags: int = 0) -> tuple[str, int]`

The same, and also gives the number of replacements.

### `split(pattern: str, string: str, maxsplit: int = 0, flags: int = 0) -> list[str]`

Cuts the text at each match.

```python
import re

print(re.sub(r"\s+", " ", "a   b \n c"))
print(re.sub(r"(\d+)-(\d+)", r"\2/\1", "05-24"))
print(re.sub(r"\d+", lambda m: str(int(m.group()) * 2), "3 and 10"))
print(re.subn(r"a", "o", "banana"), re.split(r"[,;]\s*", "a, b;c"))
```

```text
a b c
24/05
6 and 20
('bonono', 3) ['a', 'b', 'c']
```

### `escape(text: str) -> str`

Puts backslashes in a text, so that it matches exactly itself. Use it to search for text that a user gave.

```python
import re

print(re.escape("1+1"), re.findall(re.escape("1+1"), "1+1=2"))
```

```text
1\+1 ['1+1']
```

## Compiled patterns

### `compile(pattern: str, flags: int = 0) -> Pattern`

Prepares a pattern that you use many times. A `Pattern` has the same functions as methods, without the first argument.

```python
import re

word = re.compile(r"[a-z]+", re.IGNORECASE)
print(word.findall("Hello, World 2"), word.sub("*", "Hi you"))
```

```text
['Hello', 'World'] * *
```

## Flags

| Flag | Meaning |
|---|---|
| `re.IGNORECASE`, `re.I` | capitals and small letters are the same |
| `re.MULTILINE`, `re.M` | `^` and `$` match at every line |
| `re.DOTALL`, `re.S` | `.` matches a line end too |
| `re.VERBOSE`, `re.X` | spaces and comments in the pattern don't count |

Join several with `|`: `re.I | re.M`.

## Match

### `Match.group(which: int | str = 0) -> str`

The text of a group, by number or name. `0` is the whole match. `m["name"]` works too.

### `Match.groups(default: str = None) -> list[str]`

All groups. In Python this is a tuple.

### `Match.groupdict(default: str = None) -> dict[str, str]`

All named groups.

### `Match.start(which: int | str = 0) -> int`

### `Match.end(which: int | str = 0) -> int`

### `Match.span(which: int | str = 0) -> tuple[int, int]`

Where the match, or a group, starts and ends.

```python
import re

m = re.match(r"(?P<user>\w+)@(?P<site>\w+)", "ann@shop.com")
if m:
    print(m.group(), m["user"], m.groups(), m.groupdict(), m.span("site"))
```

```text
ann@shop ann ('ann', 'shop') {'user': 'ann', 'site': 'shop'} (4, 8)
```

## Errors

A pattern that isn't valid raises `re.error`. Patterns are checked when the program runs, not when it is compiled.

> **Speed:** a program that does very many small matches can be slower than in Python. For simple cases, `in`, `split` and `startswith` of [`str`](str.md) are much faster.
