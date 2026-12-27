# 6. Text

A `str` is Unicode text and can't be changed. Methods give a new text.

```python
s = "Hello, Wörld"
print(len(s), s[0], s[-1], s[7:], s[::-1])
print(s.upper(), s.lower(), s.swapcase())
print(s.replace("l", "L"), s.find("W"), s.count("l"))
print(s.startswith("Hell"), s.endswith("!"), "ello" in s)
print("ab" * 3, "a" + "b", "a" "b", "abc" < "abd")
print(ord("A"), chr(66))
```

```text
12 H d Wörld dlröW ,olleH
HELLO, WÖRLD hello, wörld hELLO, wÖRLD
HeLLo, WörLd 7 3
True False True
ababab ab ab True
65 B
```

## Splitting and joining

```python
print("a,b,,c".split(","))
print("  many   spaces ".split())
print("k=v=w".split("=", 1), "one\ntwo".splitlines())
print(", ".join(["x", "y", "z"]))
print("user@site".partition("@"))
```

```text
['a', 'b', '', 'c']
['many', 'spaces']
['k', 'v=w'] ['one', 'two']
x, y, z
('user', '@', 'site')
```

## Cleaning and padding

```python
print("[" + "  hi ".strip() + "]", "xxhixx".strip("x"))
print("[" + "hi".ljust(5) + "]", "[" + "hi".rjust(5) + "]", "[" + "hi".center(6, "*") + "]")
print("7".zfill(3), "file.txt".removesuffix(".txt"))
print("hello world".title(), "hello".capitalize())
```

```text
[hi] hi
[hi   ] [   hi] [**hi**]
007 file
Hello World Hello
```

## Asking about a text

```python
print("123".isdigit(), "abc".isalpha(), "a1".isalnum(), "  ".isspace(), "ABC".isupper())
```

```text
True True True True True
```

## All methods

| Group | Methods |
|---|---|
| Letters | `upper` `lower` `title` `capitalize` `swapcase` `casefold` |
| Search | `find` `rfind` `index` `rindex` `count` `startswith` `endswith` |
| Split and join | `split` `rsplit` `splitlines` `partition` `rpartition` `join` |
| Change | `replace` `strip` `lstrip` `rstrip` `removeprefix` `removesuffix` `expandtabs` |
| Pad | `ljust` `rjust` `center` `zfill` |
| Ask | `isdigit` `isdecimal` `isnumeric` `isalpha` `isalnum` `isspace` `isupper` `islower` `istitle` `isascii` `isidentifier` |
| Format | `format` |

`find` gives `-1` if there is no match, while `index` raises `ValueError`.

## F-strings

Put `f` in front of a text to use values in it:

<!-- {% raw %} -->
```python
name = "Ann"
score = 0.8537
print(f"{name} has {score}")
print(f"{name!r} {2 + 3} {name.lower()} {{braces}}")
print(f"{score:.2f} {score:.1%}")
print(f"{name=} {score * 2=:.1f}")
```
<!-- {% endraw %} -->

```text
Ann has 0.8537
'Ann' 5 ann {braces}
0.85 85.4%
name='Ann' score * 2=1.7
```

After `:` comes the format: `[fill][align][sign][#][0][width][,][.precision][kind]`.

```python
n = 1234567
print(f"[{42:5}] [{42:<5}] [{42:^5}] [{42:05}]")
print(f"[{'ab':5}] [{'ab':>5}] [{'ab':*^6}]")
print(f"{n:,} {n:_} {42:+}")
print(f"{255:x} {255:#x} {255:08b} {8:o}")
print(f"{3.14159:.3f} {3.14159:8.2f}| {12345.678:.2e} {12345.678:,.1f}")
```

```text
[   42] [42   ] [ 42  ] [00042]
[ab   ] [   ab] [**ab**]
1,234,567 1_234_567 +42
ff 0xff 11111111 10
3.142     3.14| 1.23e+04 12,345.7
```

| Kind | For | Meaning |
|---|---|---|
| `d` | `int` | decimal |
| `x` `X` `o` `b` | `int` | hexadecimal, octal, binary; `#` adds `0x`, `0o` or `0b` |
| `f` | numbers | digits after the point |
| `e` | numbers | with an exponent |
| `g` | numbers | the shorter of the two |
| `%` | numbers | percent |

`str.format` and `%` work too:

```python
print("{} is {:.1f}".format("pi", 3.14159))
print("%s: %d items, %.2f" % ("box", 3, 1.5))
```

```text
pi is 3.1
box: 3 items, 1.50
```

`.format` needs its text right in front of it. `text.format(x)` with a variable is a compile error.

## Escapes

`\n` new line, `\t` tab, `\\` backslash, `\"` and `\'` quotes, `\0` zero, `\x41`, `\u00e9` and `\U0001F600` characters by number. In a raw text such as `r"\d+"` a backslash is just a backslash.

For patterns in text, see `re` in the [library](library/re.md).

Next: [Classes](07-classes.md)
