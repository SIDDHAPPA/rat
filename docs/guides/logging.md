# Log and find mistakes

## Read an error

If nobody catches an exception, the program ends and shows what happened and where:

```python
def third(xs: list[int]) -> int:
    return xs[2]


def main():
    print(third([1, 2, 3]))
    print(third([1, 2]))
```

```text
3
RatError: IndexError: list index out of range
  --> example.rat:2
```

The number after the file is the line in your program.

## Look at values

Print the values that you aren't sure about. In an f-string, `=` after a value shows its name too. Texts are shown as `repr` shows them, so you see what a text really contains, such as spaces and line ends:

```python
price = 4
line = "tea \n"
print(f"{price=} {line=} {price * 2=}")
```

```text
price=4 line='tea \n' price * 2=8
```

## Check what must be true

`assert` stops the program if a condition is false. Use it for things that can only be wrong if the program has a mistake:

```python
def average(xs: list[float]) -> float:
    assert len(xs) > 0, "average of nothing"
    return sum(xs) / len(xs)


print(average([1.0, 2.0]))
print(average([]))
```

```text
1.5
RatError: AssertionError: average of nothing
  --> example.rat:2
```

For wrong input from a user, raise a `ValueError`, so that the program can react to it.

## Log what happens

For a program that runs for a long time, use [`logging`](../library/logging.md) and not `print`. You can then choose how much you want to see:

```python
import logging

logging.basicConfig(level=logging.INFO, format="%(levelname)s: %(message)s")


def import_rows(rows: list[str]) -> int:
    done = 0
    for number, row in enumerate(rows, start=1):
        logging.debug("row %d: %s", number, row)
        try:
            int(row)
            done += 1
        except ValueError as e:
            logging.warning("row %d skipped: %s", number, str(e))
    logging.info("%d of %d rows imported", done, len(rows))
    return done


import_rows(["1", "x", "3"])
```

```text
WARNING: row 2 skipped: invalid literal for int() with base 10: 'x'
INFO: 2 of 3 rows imported
```

Set `level=logging.DEBUG` to see every row, and `filename="import.log"` to write to a file.
