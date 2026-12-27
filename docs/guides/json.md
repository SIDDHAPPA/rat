# Work with JSON

## Read a list of records

Tell Rat which type the data has. Values of different types need a union, such as `str | int`:

```python
import json

text = '[{"name": "Ann", "age": 31}, {"name": "Bob", "age": 25}]'
rows: list[dict[str, str | int]] = json.loads(text)
for row in rows:
    print(row["name"], row["age"])
```

```text
Ann 31
Bob 25
```

## Turn it into objects

Objects are easier to work with than dicts. Convert the data once, right after reading it:

```python
import json


class Person:
    name: str
    age: int


def to_person(row: dict[str, str | int]) -> Person:
    name, age = row["name"], row["age"]
    if isinstance(name, str) and isinstance(age, int):
        return Person(name, age)
    raise ValueError(f"not a person: {row}")


rows: list[dict[str, str | int]] = json.loads('[{"name": "Ann", "age": 31}]')
people = [to_person(row) for row in rows]
print(people[0].name, people[0].age + 1)
```

```text
Ann 32
```

## Write objects

`json.dumps` takes built-in types, so make a dict first:

```python
import json


class Point:
    x: int
    y: int

    def to_dict(self) -> dict[str, int]:
        return {"x": self.x, "y": self.y}


print(json.dumps([p.to_dict() for p in [Point(1, 2), Point(3, 4)]]))
```

```text
[{"x": 1, "y": 2}, {"x": 3, "y": 4}]
```

## Make it readable

```python
import json

print(json.dumps({"width": 80, "height": 24}, indent=2))
```

```text
{
  "width": 80,
  "height": 24
}
```

## Keep settings in a file

```python
import json
import os


def load_settings(path: str) -> dict[str, int]:
    settings = {"width": 80, "height": 24}
    try:
        with open(path) as f:
            saved: dict[str, int] = json.load(f)
            settings.update(saved)
    except FileNotFoundError:
        pass
    except json.JSONDecodeError:
        print(f"{path} is damaged, using the defaults")
    return settings


with open("settings.json", "w") as f:
    json.dump({"width": 120}, f)
print(load_settings("settings.json"), load_settings("missing.json"))
os.remove("settings.json")
```

```text
{'width': 120, 'height': 24} {'width': 80, 'height': 24}
```

All functions are in [`json`](../library/json.md).
