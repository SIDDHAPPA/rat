# Get data from the internet

The module [`requests`](../library/requests.md) asks other servers for data. If you know the Python package of that name, you know this one.

> **Note:** this needs a version of Rat newer than 1.0.5. The first program that uses `requests` needs the internet when it is built, and takes a little longer.

## Get a value

Many services answer with JSON. This one gives the weather, without a key:

```python
import requests

address = "https://api.open-meteo.com/v1/forecast"
options: dict[str, float | str] = {"latitude": 48.86, "longitude": 2.35, "current": "temperature_2m"}
r = requests.get(address, params=options, timeout=10)
r.raise_for_status()
data: dict[str, float | str | dict[str, float | str]] = r.json()
now = data["current"]
if isinstance(now, dict):
    print("In Paris it is", now["temperature_2m"], "degrees")
```

- **`timeout`** ends the wait if the server doesn't answer. Always give one.
- **`raise_for_status()`** raises an exception if the server reports an error.
- **The type** of `data` has to be written, since Rat can't know what a server sends. To find it out, print `r.text` first. Write a type for every kind of value, such as `float | str`.

## Send data

```python
import os
import requests

key = os.environ.get("NOTES_KEY", "")
r = requests.post(
    "https://example.com/notes",
    json={"title": "Call Ann", "minutes": 20, "tags": ["work"]},
    headers={"Authorization": f"Bearer {key}"},
    timeout=10,
)
print(r.status_code, r.text)
```

A dict that is written in the call can have values of any type. In a variable, such a dict needs its type: `note: dict[str, str | int | list[str]] = {...}`.

Keep keys and passwords in the environment, not in the program.

## Save a picture

`text` is for text. `content` has the answer as [`bytes`](../library/bytes.md):

```python
import requests


def save(url: str, path: str) -> None:
    r = requests.get(url, timeout=30)
    r.raise_for_status()
    with open(path, "wb") as f:
        f.write(r.content)
```

To send a file, use `files=`: see [Uploads](../library/requests.md#uploads). Both need a version of Rat newer than 1.0.5.

## Handle problems

A connection can always fail, so catch the exceptions where you can do something about them.

```python
import requests


def load(url: str) -> str:
    try:
        r = requests.get(url, timeout=5)
        r.raise_for_status()
        return r.text
    except requests.Timeout:
        return "The server is too slow"
    except requests.HTTPError as e:
        return f"The server says {e.response.status_code}"
    except requests.ConnectionError:
        return "No connection"


print(load("http://127.0.0.1:1/"))
```

```text
No connection
```

## Ask several servers at once

A program mostly waits here, so ask in threads of their own:

```python
import requests


def size(url: str) -> int:
    return len(requests.get(url, timeout=10).text)


urls = ["https://www.python.org", "https://www.rust-lang.org", "https://ratlang.github.io"]
tasks = [spawn(size, url) for url in urls]
for url, task in zip(urls, tasks):
    print(url, task.join())
```

## Next steps

- [`requests`](../library/requests.md): all functions and exceptions
- [Work with JSON](json.md)
- [Build a web page](web.md), to show what you got
