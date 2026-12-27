# Work with CSV tables

CSV is the format in which Excel and most databases can save a table. Always read it with the module `csv` and not with `split(",")`, because a value can contain a comma itself.

## Add up a column

```python
import csv
import os
from pathlib import Path

Path("sales.csv").write_text('item,shop,price\ntea,north,2.50\n"cake, large",south,12.00\ntea,south,2.75\n')

total = 0.0
with open("sales.csv") as f:
    for row in csv.DictReader(f):
        total += float(row["price"])
print(f"{total:.2f}")
os.remove("sales.csv")
```

```text
17.25
```

Every value is a text. Convert numbers with `int` or `float`.

## Add up by group

```python
import csv
from collections import defaultdict

lines = ["item,price", "tea,2.50", "cake,12.00", "tea,2.75"]
by_item: defaultdict[str, float] = defaultdict(float)
for row in csv.DictReader(lines):
    by_item[row["item"]] += float(row["price"])
for item, price in sorted(by_item.items(), key=lambda pair: -pair[1]):
    print(f"{item:<6}{price:>7.2f}")
```

```text
cake    12.00
tea      5.25
```

## Write a table

```python
import csv
import os
from pathlib import Path

with open("out.csv", "w") as f:
    table = csv.DictWriter(f, fieldnames=["name", "points"], lineterminator="\n")
    table.writeheader()
    table.writerow({"name": "Ann, A.", "points": 7})
    table.writerow({"name": "Bob", "points": 9})
print(Path("out.csv").read_text(), end="")
os.remove("out.csv")
```

```text
name,points
"Ann, A.",7
Bob,9
```

## Tables with semicolons

In many countries, Excel puts `;` between the values:

```python
import csv

for row in csv.reader(["name;price", "tea;2,50"], delimiter=";"):
    print(row)
```

```text
['name', 'price']
['tea', '2,50']
```

To read `2,50` as a number, write `float(text.replace(",", "."))`.

All functions are in [`csv`](../library/csv.md).
