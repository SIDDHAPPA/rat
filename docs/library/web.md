# web

A small web server, for a page or a service that your program offers. Python doesn't have this module. For a complete program, see [Build a web page](../guides/web.md).

> **Note:** this needs Rat 1.0.5 or newer. `rat --version` shows yours.

### `serve(handler, port: int = 8000, host: str = "127.0.0.1") -> None`

Starts the server and prints its address. For each request, it calls `handler`, a function that takes a `Request` and returns a `Response`. It goes on until the program is stopped, for example with Ctrl+C or `sys.exit()`.

```python
from web import Request, Response, escape, serve


def handle(request: Request) -> Response:
    if request.path == "/":
        name = request.query.get("name", "you")
        return Response(f"<h1>Hello {escape(name)}</h1>")
    return Response("Not found", 404)


serve(handle, port=8000)
```

Now `http://localhost:8000/?name=Ann` shows "Hello Ann".

- **One at a time:** requests are answered one after the other, so the handler can change shared data without a [`Mutex`](threads.md#shared-values). Slow connections don't hold up the others, but a slow handler does.
- **Errors:** if the handler raises an exception, the visitor gets the status 500, the error is shown in the terminal, and the server goes on.
- **Who can open it:** only your own computer. With `host="0.0.0.0"`, others in your network can open it too.
- **Port:** if the port is in use, `serve` raises an `OSError`. With `port=0`, the system chooses a free one.

## Request

| | |
|---|---|
| `method: str` | `"GET"`, `"POST"` and so on |
| `path: str` | such as `"/tasks/new"`, without the part after `?` |
| `query: dict[str, str]` | the values after `?` |
| `headers: dict[str, str]` | the names are in small letters, such as `"content-type"` |
| `body: str` | what was sent, up to 32 MB of UTF-8 text |

### `Request.form() -> dict[str, str]`

The fields of an HTML form that was sent with `method="post"`.

A request can be made by hand to test a handler: `Request(method, path, query, headers, body)`.

```python
from web import Request, Response


def handle(request: Request) -> Response:
    return Response("Saved " + request.form()["title"], 201)


answer = handle(Request("POST", "/tasks", {}, {}, "title=Call+Ann&day=friday"))
print(answer.status, answer.body)
```

```text
201 Saved Call Ann
```

## Response

### `Response(body: str = "", status: int = 200, content_type: str = "text/html", headers: dict[str, str] | None = None)`

An answer. For JSON, use `Response(json.dumps(data), content_type="application/json")`. All values can be changed later, such as `response.headers["Cache-Control"] = "no-store"`.

### `redirect(url: str, status: int = 303) -> Response`

Sends the browser to another page, for example after a form was saved.

### `send_file(folder: str, path: str) -> Response`

The file `path` in `folder`, also if it isn't text, such as a picture. For a folder, it sends the `index.html` in it. If there is no such file, or if it is outside of `folder`, the answer has the status 404. So `send_file("site", request.path)` is safe for any path.

### `escape(text: str) -> str`

Replaces `<`, `>`, `&` and quotes, so that a text from a visitor can't add HTML to your page. Use it for every such text.

```python
from web import escape

print(escape("<script>"))
```

```text
&lt;script&gt;
```

## Not included

Encrypted connections (HTTPS), uploads of files that aren't text, and WebSockets. To send requests to other servers, use [`requests`](requests.md). If a page should be on the internet, put a server such as Caddy or nginx in front, which adds HTTPS.
