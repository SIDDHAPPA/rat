# Work with text

## Clean up what somebody typed

```python
raw = "   ANN    van  Dyk \n"
name = " ".join(raw.split()).title()
print(name)
```

```text
Ann Van Dyk
```

`split()` without an argument cuts at any number of spaces, and leaves none behind.

## Take a line apart

```python
line = "2024-05-01 ERROR disk full"
day, level, message = line.split(" ", 2)
print(day, level, message, sep=" | ")
key, _, value = "path = /home/ann".partition("=")
print(key.strip(), value.strip())
```

```text
2024-05-01 | ERROR | disk full
path /home/ann
```

## Count words

```python
import re
from collections import Counter

text = "The cat saw the dog. The dog ran."
words = re.findall(r"[a-z]+", text.lower())
for word, count in Counter(words).most_common(3):
    print(word, count)
```

```text
the 3
dog 2
cat 1
```

## Check a format

```python
import re


def is_plate(text: str) -> bool:
    return re.fullmatch(r"[A-Z]{2}-\d{3}", text) is not None


print(is_plate("AB-123"), is_plate("AB-12"), is_plate("xAB-123"))
```

```text
True False False
```

## Find and change with a pattern

```python
import re

text = "Call 555-1234 or 555-9876."
print(re.findall(r"\d{3}-\d{4}", text))
print(re.sub(r"(\d{3})-\d{4}", r"\1-****", text))
```

```text
['555-1234', '555-9876']
Call 555-**** or 555-****.
```

## Line up columns

```python
rows = [("tea", 2.5), ("cake", 12.0)]
for name, price in rows:
    print(f"{name:<8}{price:>8.2f}")
print("-" * 16)
```

```text
tea         2.50
cake       12.00
----------------
```

`<8` means left in 8 places, and `>8.2f` right in 8 places with two digits. All formats are in [Text](../06-text.md#f-strings).

## Build a long text

Collect the parts in a list and join them at the end:

```python
parts: list[str] = []
for n in range(1, 4):
    parts.append(f"{n} squared is {n * n}")
print("\n".join(parts))
```

```text
1 squared is 1
2 squared is 4
3 squared is 9
```

See also [`str`](../library/str.md) for all methods and [`re`](../library/re.md) for patterns.
