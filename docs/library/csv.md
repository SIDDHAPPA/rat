# csv

Reads and writes tables as text, as programs like Excel save them. It takes care of commas and quotes inside of values.

```python
import csv
import os

with open("people.csv", "w") as f:
    table = csv.writer(f)
    table.writerow(["name", "age"])
    table.writerows([["Ann, A.", 31], ["Bob", 25]])

with open("people.csv") as f:
    for row in csv.DictReader(f):
        print(row["name"], int(row["age"]) + 1)
os.remove("people.csv")
```

```text
Ann, A. 32
Bob 26
```

## Read

### `reader(file, delimiter: str = ",", quotechar: str = "\"") -> Iterator[list[str]]`

Gives each row as a list of texts. Turn numbers into `int` or `float` yourself.

### `DictReader(file, fieldnames: list[str] = [], delimiter: str = ",", quotechar: str = "\"")`

Gives each row as a dict. The names come from the first row, or from `fieldnames`.

Both also take a list of lines instead of a file:

```python
import csv

for row in csv.reader(["a;b", '1;"x;y"'], delimiter=";"):
    print(row)
```

```text
['a', 'b']
['1', 'x;y']
```

## Write

### `writer(file: File, delimiter: str = ",", quotechar: str = "\"", lineterminator: str = "\r\n")`

Writes rows to a file.

### `writer.writerow(row: list) -> None`

### `writer.writerows(rows: list[list]) -> None`

Write one row, or several. Values can be `str`, `int`, `float`, `bool` and `None`, which gives an empty field.

### `DictWriter(file: File, fieldnames: list[str], delimiter: str = ",", quotechar: str = "\"", lineterminator: str = "\r\n")`

Writes dicts, in the order of `fieldnames`.

### `DictWriter.writeheader() -> None`

Writes the names as the first row.

### `DictWriter.writerow(row: dict) -> None`

### `DictWriter.writerows(rows: list[dict]) -> None`

```python
import csv
import sys

out = csv.DictWriter(sys.stdout, fieldnames=["name", "n"], lineterminator="\n")
out.writeheader()
out.writerow({"name": 'The "best" tea', "n": 3})
```

```text
name,n
"The ""best"" tea",3
```

> **See also:** [Work with CSV tables](../guides/csv.md).
