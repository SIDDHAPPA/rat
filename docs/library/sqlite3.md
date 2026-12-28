# sqlite3

A database in one file, without a server. It finds, sorts and changes a few rows of many quickly, where a JSON file has to be read and written completely. For complete programs, see [Store data in a database](../guides/database.md).

> **Note:** this needs a version of Rat newer than 1.0.5. `rat --version` shows yours.

```python
import sqlite3

conn = sqlite3.connect(":memory:")
conn.execute("CREATE TABLE people (id INTEGER PRIMARY KEY, name TEXT, age INTEGER)")
with conn:
    conn.execute("INSERT INTO people (name, age) VALUES (?, ?)", ("Ann", 30))
    conn.executemany("INSERT INTO people (name, age) VALUES (?, ?)", [("Bob", 25), ("Cat", None)])
rows: list[tuple[str, int | None]] = conn.execute("SELECT name, age FROM people ORDER BY name").fetchall()
for name, age in rows:
    print(name.upper(), age)
conn.close()
```

```text
ANN 30
BOB 25
CAT None
```

Rat uses the SQLite library of the system. macOS and Windows have it. On Linux, it is in the package `libsqlite3-0` or `sqlite-libs`, if it isn't there already.

### `connect(database, timeout: float = 5.0, isolation_level="", uri: bool = False) -> Connection`

Opens the file, and makes it if there is none. `":memory:"` keeps everything in memory. If another program is writing, it waits up to `timeout` seconds.

## Values in a query

Put `?` in the query and give the values separately, as a tuple or list. One value needs a comma: `(name,)`. With names, use `:name` and a dict:

```python
import sqlite3

conn = sqlite3.connect(":memory:")
print(conn.execute("SELECT :a, upper(:b)", {"a": 1, "b": "it's"}).fetchone())
```

```text
(1, "IT'S")
```

Never put values into the text of the query with an f-string. A value such as `x' OR '1'='1` could then change what the query does.

A value can be an `int`, `float`, `str`, `bytes`, `bool` or None. For others, such as a date, store `str(value)`.

## The types of a row

The compiler can't know what is in the database, so say it where you need it:

| | |
|---|---|
| `rows: list[tuple[int, str]] = cur.fetchall()` | all rows |
| `row: tuple[int, str] \| None = cur.fetchone()` | one row, or None if there is no more |
| `n: int = cur.fetchone()[0]` | one value |
| `title: str = row["title"]` | one value of a `Row` |

If the database has something else there, it raises `TypeError`. Use `int | None` for a column that can be empty.

Without a type, each value has the type `int | float | str | bytes | None`. It can be printed, compared and stored again; for more, use `isinstance`.

## Connection

| | |
|---|---|
| `execute(sql, values)` | runs one statement, and gives a `Cursor` |
| `executemany(sql, rows)` | runs it once for each row; much faster than a loop with `commit` |
| `executescript(sql)` | runs several statements with `;` between them |
| `commit()`, `rollback()` | keep the changes, or drop them |
| `cursor() -> Cursor` | a cursor of its own |
| `backup(target)` | copies everything to another connection |
| `close()` | closes the file; changes without `commit()` are lost |
| `in_transaction: bool` | are there changes that aren't kept yet? |
| `total_changes: int` | how many rows were changed |
| `isolation_level` | `None` keeps every change at once |
| `row_factory` | `sqlite3.Row` gives rows with names, see below |

`with conn:` keeps the changes at the end, or drops them all if there was an exception. It doesn't close the connection.

## Cursor

| | |
|---|---|
| `fetchone()`, `fetchmany(n)`, `fetchall()` | the next row, some, or all that are left |
| `for row in cursor:` | one row at a time |
| `rowcount: int` | how many rows were changed; `-1` after a `SELECT` |
| `lastrowid: int` | the id of the row that was added last |
| `description` | one tuple per column; the first item is its name |

`execute`, `executemany`, `executescript` and `close` work here too.

## Rows with names

```python
import sqlite3

conn = sqlite3.connect(":memory:")
conn.row_factory = sqlite3.Row
for row in conn.execute("SELECT 1 AS id, 'tea' AS title"):
    title: str = row["title"]
    print(row["id"], title.upper(), row.keys(), dict(row))
```

```text
1 TEA ['id', 'title'] {'id': 1, 'title': 'tea'}
```

## Exceptions

All of these are a `sqlite3.Error`.

| | |
|---|---|
| `IntegrityError` | a rule of the table was broken, such as `UNIQUE` or `NOT NULL` |
| `OperationalError` | a mistake in the SQL, no such table, or the file is locked |
| `ProgrammingError` | the wrong number of values, or the connection is closed |
| `InterfaceError`, `DataError`, `InternalError`, `NotSupportedError` | rare |

```python
import sqlite3

conn = sqlite3.connect(":memory:")
conn.execute("CREATE TABLE users (name TEXT UNIQUE)")
try:
    with conn:
        conn.execute("INSERT INTO users VALUES ('Ann')")
        conn.execute("INSERT INTO users VALUES ('Ann')")
except sqlite3.IntegrityError as e:
    print(e)
print(conn.execute("SELECT count(*) FROM users").fetchone()[0])
```

```text
UNIQUE constraint failed: users.name
0
```

## Not included

`create_function` and the like, `iterdump`, `detect_types`, and your own functions as `row_factory`. `description` is a list, not a tuple, and `lastrowid` raises an error before the first `execute`.
