# Build a web page

The [`web`](../library/web.md) module turns a program into a web server. The browser shows the page, and Rat does the work.

> **Note:** this needs a version of Rat after 1.0.4. `rat --version` shows yours.

## Show and change data

This program keeps a shopping list. Save it as `shop.rat`:

```python
# file: shop.rat
from web import Request, Response, escape, redirect, serve

items = ["milk", "bread"]


def page() -> str:
    rows = "".join(f"<li>{escape(item)}</li>" for item in items)
    return f"""<!DOCTYPE html>
<title>Shopping</title>
<h1>Shopping</h1>
<ul>{rows}</ul>
<form method="post" action="/add">
  <input name="item" aria-label="New item" autofocus>
  <button>Add</button>
</form>"""


def handle(request: Request) -> Response:
    if request.method == "GET" and request.path == "/":
        return Response(page())
    if request.method == "POST" and request.path == "/add":
        item = request.form().get("item", "").strip()
        if item:
            items.append(item)
        return redirect("/")
    return Response("Not found", 404)


if __name__ == "__main__":
    serve(handle, port=8000)
```

Start it with `rat run shop.rat`, and open `http://localhost:8000`. Ctrl+C stops it.

- `escape` shows what somebody typed as text, never as HTML.
- `redirect` shows the list again after a form, so that reloading the page doesn't add the item twice.

## Answer a script with JSON

A page with JavaScript usually asks for data. Declare the type of what you read, as in [Work with JSON](json.md):

```python
import json
from web import Request, Response, serve


def handle(request: Request) -> Response:
    try:
        numbers: list[int] = json.loads(request.body)
    except ValueError as e:
        return Response(json.dumps({"error": str(e)}), 400, "application/json")
    return Response(json.dumps({"sum": sum(numbers)}), content_type="application/json")


serve(handle)
```

## Send files

Put the HTML, CSS, scripts and pictures into a folder, and send what the browser asks for:

```python
from web import Request, Response, send_file, serve


def handle(request: Request) -> Response:
    return send_file("site", request.path)


serve(handle)
```

`http://localhost:8000/` shows `site/index.html`. Files outside of `site` can't be opened.

## Keep data in an object

Use a function inside a function if the handler needs an object. A `lambda` can't change it.

```python
from web import Request, Response, serve


class Counter:
    def __init__(self) -> None:
        self.visits = 0


def main() -> None:
    counter = Counter()

    def handle(request: Request) -> Response:
        counter.visits += 1
        return Response(f"Visit {counter.visits}")

    serve(handle)
```

## Test it

A handler is a normal function, so a test doesn't need a server. With `shop.rat` from above:

```python
# file: test_shop.rat
from shop import handle
from web import Request


def test_unknown_page():
    assert handle(Request("GET", "/nothing", {}, {}, "")).status == 404
```

Every website that you visit can send requests to a server on your own computer. If yours changes something important, check first that `request.headers.get("host")` is your address, and accept only JSON.
