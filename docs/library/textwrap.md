# textwrap

Breaks long text into lines, and changes how it is indented.

### `wrap(text: str, width: int = 70, initial_indent: str = "", subsequent_indent: str = "") -> list[str]`

Breaks the text into lines of at most `width` characters. `initial_indent` goes in front of the first line, `subsequent_indent` in front of the others.

### `fill(text: str, width: int = 70, initial_indent: str = "", subsequent_indent: str = "") -> str`

The same, as one text with line ends.

```python
import textwrap

text = "Rat checks the types of a program before it runs."
print(textwrap.wrap(text, width=24))
print(textwrap.fill(text, width=24, initial_indent="* ", subsequent_indent="  "))
```

```text
['Rat checks the types of', 'a program before it', 'runs.']
* Rat checks the types
  of a program before it
  runs.
```

### `shorten(text: str, width: int, placeholder: str = " [...]") -> str`

Cuts the text at a word so that it fits, and marks that something is missing.

```python
import textwrap

print(textwrap.shorten("a long line of words", width=14))
print(textwrap.shorten("a long line of words", width=14, placeholder="..."))
```

```text
a long [...]
a long line...
```

### `dedent(text: str) -> str`

Removes the spaces that all lines have in front. Use it for long texts inside indented code.

### `indent(text: str, prefix: str) -> str`

Puts `prefix` in front of every line that isn't empty.

```python
import textwrap


def usage() -> str:
    return textwrap.dedent("""\
        Usage: shop ITEM
          --help  show this
        """)


print(usage(), end="")
print(textwrap.indent("one\ntwo", "> "))
```

```text
Usage: shop ITEM
  --help  show this
> one
> two
```
