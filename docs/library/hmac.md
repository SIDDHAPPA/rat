# hmac

Checksums with a secret key. Only somebody who knows the key can make the right one, so they show who sent a message. Many services sign their messages this way.

> **Note:** this needs a version of Rat newer than 1.0.5. `rat --version` shows yours.

### `new(key: bytes, msg: bytes = None, digestmod: str) -> HMAC`

Starts one. `digestmod` is a kind such as `"sha256"` or `hashlib.sha256`. The result has `update`, `digest`, `hexdigest` and `copy`, like those of [`hashlib`](hashlib.md#hash).

### `digest(key: bytes, msg: bytes, digest: str) -> bytes`

The same in one step.

### `compare_digest(a, b) -> bool`

Compares two texts or two `bytes`, and always takes the same time. With `==`, the time shows how much of a guess was right.

```python
import hashlib
import hmac

key = b"our secret"
message = b"pay 10 to Ann"
signature = hmac.new(key, message, hashlib.sha256).hexdigest()
print(signature)


def is_real(message: bytes, signature: str) -> bool:
    return hmac.compare_digest(hmac.new(key, message, "sha256").hexdigest(), signature)


print(is_real(message, signature), is_real(b"pay 99 to Ann", signature))
```

```text
5b56f3c3d3e4066ded2e0e8ed07d08dc579dad1c19231604c83eed89532ea23b
True False
```
