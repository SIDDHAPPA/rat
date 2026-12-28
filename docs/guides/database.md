# Store data in a database

A JSON file is written completely after each change, and can only be read as a whole. With a lot of data, or if several programs use it, take a database. [`sqlite3`](../library/sqlite3.md) keeps one in a single file.

> **Note:** this needs a version of Rat newer than 1.0.5. `rat --version` shows yours.

## A small store

One class for everything that touches the database keeps the SQL in one place:

```python
# file: store.rat
import sqlite3
from dataclasses import dataclass


@dataclass
class Task:
    id: int
    title: str
    done: bool


class Store:
    def __init__(self, path: str) -> None:
        self.db = sqlite3.connect(path)
        self.db.execute("CREATE TABLE IF NOT EXISTS tasks (id INTEGER PRIMARY KEY, title TEXT NOT NULL, done INTEGER NOT NULL DEFAULT 0)")

    def add(self, title: str) -> int:
        with self.db:
            return self.db.execute("INSERT INTO tasks (title) VALUES (?)", (title,)).lastrowid

    def finish(self, id: int) -> bool:
        with self.db:
            return self.db.execute("UPDATE tasks SET done = 1 WHERE id = ?", (id,)).rowcount > 0

    def find(self, word: str) -> list[Task]:
        rows: list[tuple[int, str, int]] = self.db.execute(
            "SELECT id, title, done FROM tasks WHERE title LIKE ? ORDER BY id", (f"%{word}%",)
        ).fetchall()
        return [Task(id, title, done == 1) for id, title, done in rows]


if __name__ == "__main__":
    store = Store(":memory:")
    for title in ["buy milk", "call Ann", "buy bread"]:
        store.add(title)
    print(store.finish(3), store.finish(99))
    for task in store.find("buy"):
        print(task)
```

```text
True False
Task(id=1, title='buy milk', done=False)
Task(id=3, title='buy bread', done=True)
```

With a path such as `"tasks.db"` instead of `":memory:"`, the tasks are still there the next time.

- **`?` for values:** a title such as `it's` works, and nobody can change the query with it.
- **`with self.db:`** keeps the change at the end. After an exception, nothing of it is kept.
- **The type of `rows`** tells Rat what the columns are, so `title` is a `str` from there on.

## Add many rows

Each `with` waits until the disk has the data. So put many rows into one:

```python
import sqlite3

conn = sqlite3.connect(":memory:")
conn.execute("CREATE TABLE points (x INTEGER, y REAL)")
with conn:
    conn.executemany("INSERT INTO points VALUES (?, ?)", [(i, i * 0.5) for i in range(100_000)])
total: float = conn.execute("SELECT sum(y) FROM points WHERE x < 1000").fetchone()[0]
print(total)
```

```text
249750.0
```

If you often search by a column, an index makes it fast: `CREATE INDEX by_x ON points (x)`.

## Move from JSON

```python
import json
import sqlite3

saved = '[{"title": "buy milk", "note": "2 litres"}, {"title": "call Ann", "note": null}]'
items: list[dict[str, str | None]] = json.loads(saved)
conn = sqlite3.connect(":memory:")
conn.execute("CREATE TABLE tasks (title TEXT, note TEXT)")
with conn:
    conn.executemany("INSERT INTO tasks VALUES (:title, :note)", items)
for row in conn.execute("SELECT title, note FROM tasks"):
    print(row)
```

```text
('buy milk', '2 litres')
('call Ann', None)
```

## Next steps

- [`sqlite3`](../library/sqlite3.md): all methods and exceptions
- [Build a web page](web.md), to show what is in the database
