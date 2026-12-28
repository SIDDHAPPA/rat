# requests

Gets data from other servers, and sends data to them. It works like the Python package `requests`, but it comes with Rat. For complete programs, see [Get data from the internet](../guides/internet.md).

> **Note:** this needs a version of Rat newer than 1.0.5. `rat --version` shows yours.

```python
import requests

r = requests.get("https://api.github.com/repos/python/cpython", timeout=10)
r.raise_for_status()
data: dict[str, int | str | bool | None | list[str] | dict[str, int | str | bool | None]] = r.json()
print(data["stargazers_count"])
```

The first program that uses `requests` needs the internet when it is built, and takes a little longer. Rat then downloads and builds a library for encrypted connections, once for this computer. The programs contain it, so they also run elsewhere.

## Functions

### `requests.get(url: str, params=None, ...) -> Response`

Asks for a page or for data. `params` are added after the `?` of the address: `requests.get(url, params={"q": "two words", "page": 2})` asks for `url?q=two+words&page=2`. A `None` is left out, and a list is written once per item.

### `requests.post(url: str, data=None, json=None, ...) -> Response`

Sends data. With `json=`, the value is sent as JSON; it can be any value that [`json.dumps`](json.md) can write. With `data=`, a dict is sent like a form, and a `str`, `bytes` or a file opened with `"rb"` as it is. With `files=`, it [uploads files](#uploads).

### `requests.put`, `requests.patch`, `requests.delete`, `requests.head`, `requests.options`

The same for the other methods. `put` and `patch` take their arguments like `post`, and the rest like `get`.

### `requests.request(method: str, url: str, ...) -> Response`

Any method, given as text.

All of them also take these, by name:

| | |
|---|---|
| `headers: dict[str, str]` | such as `{"Authorization": f"Bearer {key}"}` |
| `timeout: float` | raise `Timeout` if the server sends nothing for so many seconds; `(3, 10)` waits 3 seconds for the connection and 10 for data |
| `auth: tuple[str, str]` | a user name and a password |
| `cookies: dict[str, str]` | cookies to send |
| `allow_redirects: bool` | follow to another address, `True` except for `head` |

Without a `timeout`, a program can wait forever for a server that doesn't answer, as in Python.

## Uploads

`files=` sends files as a form in a browser does. The keys are the names of the fields. A value is an open file, or a tuple with the name, the content and the kind of file. `data=` adds other fields.

```python
import requests


def send(path: str) -> int:
    with open(path, "rb") as f:
        r = requests.post("https://example.com/upload", files={"photo": f}, data={"title": "Holiday"}, timeout=60)
    return r.status_code


def send_text(text: str) -> int:
    part = ("notes.txt", text.encode(), "text/plain")
    return requests.post("https://example.com/upload", files={"file": part}, timeout=60).status_code
```

For several files, use a list: `files=[("photo", a), ("photo", b)]`.

## Response

| | |
|---|---|
| `status_code: int` | such as `200` |
| `ok: bool` | is the status below 400? `if response:` asks the same |
| `reason: str` | the usual name of the status, such as `"Not Found"` |
| `text: str` | the answer as text |
| `content: bytes` | the answer as [`bytes`](bytes.md), such as a picture |
| `encoding: str \| None` | how `text` is read. It can be changed: `response.encoding = "utf-8"` |
| `headers` | the headers of the answer |
| `url: str` | the address, after all redirects |

As in Python, text without a known encoding is read as ISO-8859-1 if the server calls it `text/...`. If letters such as `é` look wrong, set `encoding` before you use `text`.

### `Response.json()`

Reads the answer as JSON. As with [`json.loads`](json.md), the type has to be written: `data: dict[str, int] = response.json()`. If the text isn't JSON, it raises `json.JSONDecodeError`, which is a `ValueError`.

### `Response.iter_content(chunk_size: int = 1)`

The same `bytes` in parts, for a loop. The whole answer is in memory already.

### `Response.raise_for_status() -> None`

Raises `HTTPError` if the status is 400 or more. A status such as 404 is no exception by itself.

### `Response.headers`

Upper and lower case don't matter in the names: `headers["content-type"]`, `headers.get("Content-Type", "")`, `"etag" in headers`. For a loop, use `headers.items()`, which gives the names in small letters.

## Exceptions

All of these are a `RequestException`, which is an `OSError`. They are also in `requests.exceptions`.

| | |
|---|---|
| `ConnectionError` | no connection, or it was lost |
| `SSLError` | the connection isn't secure, for example because of a wrong certificate; a `ConnectionError` |
| `Timeout` | `ConnectTimeout` or `ReadTimeout` |
| `HTTPError` | from `raise_for_status()`; `e.response` is the answer |
| `TooManyRedirects` | more than 30 |
| `ChunkedEncodingError` | the answer broke off |
| `MissingSchema`, `InvalidSchema`, `InvalidURL`, `InvalidHeader` | a mistake in the address or in a header |

```python
import requests

try:
    print(requests.get("example.com").text)
except requests.RequestException as e:
    print("No answer:", e)
```

```text
No answer: Invalid URL 'example.com': No scheme supplied. Perhaps you meant https://example.com?
```

## Good to know

- **Certificates** are always checked, against Mozilla's list, which comes with the module. `verify=False` doesn't exist.
- **Proxies** are taken from the environment variables `HTTPS_PROXY`, `HTTP_PROXY` and `NO_PROXY`.
- **Many at once:** use [`spawn`](threads.md), as in the [guide](../guides/internet.md#ask-several-servers-at-once).

## Not included

`Session` (connections are kept open for `get` by themselves), and `stream`: an answer and an upload are always in memory as a whole. In Python, a `ConnectTimeout` is also a `ConnectionError`; in Rat, it is only a `Timeout`.
