# json

Reads and writes JSON, the usual format for exchanging data and for settings.

```python
import json

text = json.dumps({"tea": 2, "cake": 4})
print(text)
stock: dict[str, int] = json.loads(text)
print(stock["cake"] + 1)
```

```text
{"tea": 2, "cake": 4}
5
```

## Write

### `dumps(x: T, indent: int = None, sort_keys: bool = False) -> str`

Gives a value as JSON text. With `indent`, it takes several lines and is easier to read. With `sort_keys=True`, the keys come in order. It takes numbers, texts, `bool`, `None`, lists, tuples and dicts, but not objects of your classes.

### `dump(x: T, file: File) -> None`

Writes it to a file. It takes the same options.

```python
import json

print(json.dumps({"b": [1, 2], "a": None}, sort_keys=True))
print(json.dumps({"width": 80}, indent=2))
```

```text
{"a": null, "b": [1, 2]}
{
  "width": 80
}
```

## Read

### `loads(text: str) -> T`

Reads JSON text. Write the type that you expect at the variable: `x: list[int] = json.loads(text)`. Then Rat checks the text while it reads, and the values are as fast as others. Without a type, the result is [`Any`](../09-types.md#any). If the text isn't JSON, it raises `JSONDecodeError`.

### `load(file: File) -> T`

Reads it from a file.

```python
import json
import os

with open("settings.json", "w") as f:
    json.dump({"width": 80, "height": 24}, f)
with open("settings.json") as f:
    settings: dict[str, int] = json.load(f)
print(settings)
os.remove("settings.json")
```

```text
{'width': 80, 'height': 24}
```

## Types

| JSON | Rat |
|---|---|
| number | `int` or `float` |
| string | `str` |
| `true`, `false` | `bool` |
| `null` | `None`, in a type such as `int \| None` |
| array | `list[T]` |
| object | `dict[str, T]` |

If the values of an object have different types, use a union:

```python
import json

person: dict[str, str | int] = json.loads('{"name": "Ann", "age": 31}')
age = person["age"]
if isinstance(age, int):
    print(person["name"], age + 1)
```

```text
Ann 32
```

## Errors

### `JSONDecodeError`

The text isn't valid JSON. It is a `ValueError`.

```python
import json

try:
    numbers: list[int] = json.loads("[1, 2")
except json.JSONDecodeError:
    print("this isn't JSON")
```

```text
this isn't JSON
```

> **See also:** [Work with JSON](../guides/json.md), with objects of your own classes.
