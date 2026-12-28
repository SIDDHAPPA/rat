# hashlib

Checksums: a short value that changes completely if the data changes a little. Use it to see if a file was changed or damaged.

> **Note:** this needs a version of Rat newer than 1.0.5. `rat --version` shows yours.

```python
import hashlib

print(hashlib.sha256(b"hello").hexdigest())
print(hashlib.md5("é".encode()).hexdigest())
```

```text
2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824
66ddcd97cfdeabb2f6fb8a999b4bc76f
```

The functions take [`bytes`](bytes.md). For a text, use `text.encode()`.

### `sha256(data: bytes = b"") -> Hash`

### `sha224`, `sha384`, `sha512`, `sha1`, `md5`

The kinds of checksum. Use `sha256` if you can choose: `md5` and `sha1` find damage, but don't protect against people who change data on purpose.

### `new(name: str, data: bytes = b"") -> Hash`

The same, with the name as a text: `hashlib.new("sha256", data)`. An unknown name raises `ValueError`.

### `file_digest(file, digest: str) -> Hash`

The checksum of a file that was opened with `"rb"`. It reads a part at a time, so the file can be larger than the memory.

```python
import hashlib
from pathlib import Path

path = Path("data.bin")
path.write_bytes(b"some data")
with open(path, "rb") as f:
    print(hashlib.file_digest(f, "sha256").hexdigest())
path.unlink()
```

```text
1307990e6ba5ca145eb35e99182a9bec46531bc54ddf656a602c780fa0240dee
```

### `pbkdf2_hmac(hash_name: str, password: bytes, salt: bytes, iterations: int, dklen: int = None) -> bytes`

Makes a key from a password. It is slow on purpose, so that passwords can't be guessed quickly. Never store a password itself, or its plain checksum: store the salt and this key.

```python
import hashlib
import hmac
import os


def make_key(password: str, salt: bytes) -> bytes:
    return hashlib.pbkdf2_hmac("sha256", password.encode(), salt, 600_000)


salt = os.urandom(16)
key = make_key("secret", salt)
print(hmac.compare_digest(key, make_key("secret", salt)), hmac.compare_digest(key, make_key("Secret", salt)))
```

```text
True False
```

## Hash

| | |
|---|---|
| `update(data: bytes) -> None` | adds more data |
| `hexdigest() -> str` | the checksum as text |
| `digest() -> bytes` | the checksum as `bytes` |
| `copy() -> Hash` | a second one that goes on from here |
| `name`, `digest_size`, `block_size` | about the kind |

## Not included

`blake2b`, `blake2s`, `sha3` and `scrypt`.

> **See also:** [`hmac`](hmac.md), checksums with a secret key.
