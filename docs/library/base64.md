# base64

Writes [`bytes`](bytes.md) with 64 letters, digits and signs, so that they fit into text such as JSON, an address or an e-mail. This doesn't hide anything: everybody can read it back.

> **Note:** this needs a version of Rat newer than 1.0.5. `rat --version` shows yours.

```python
import base64

text = base64.b64encode(b"\x00\xffdata").decode()
print(text, base64.b64decode(text))
print(base64.urlsafe_b64encode(b"\xfb\xff\xfe"))
```

```text
AP9kYXRh b'\x00\xffdata'
b'-__-'
```

### `b64encode(s: bytes, altchars: bytes = None) -> bytes`

Gives ASCII letters as `bytes`; add `.decode()` for a `str`. `altchars` are two signs to use instead of `+` and `/`.

### `b64decode(s, altchars=None, validate: bool = False) -> bytes`

Reads a `str` or `bytes` back. A text with a wrong length raises `ValueError` (in Python `binascii.Error`, which is a `ValueError`). Other signs are skipped, unless `validate=True`.

### `urlsafe_b64encode(s: bytes) -> bytes`, `urlsafe_b64decode(s) -> bytes`

With `-` and `_` instead of `+` and `/`, for addresses and file names.

### `standard_b64encode`, `standard_b64decode`

The same as `b64encode` and `b64decode` without options.

## Not included

`b32encode`, `b16encode` (use [`bytes.hex`](bytes.md#hex)), `b85encode`, and `encode` for files.
