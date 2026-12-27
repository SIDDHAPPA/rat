# Work with dates

## Days between two dates

```python
from datetime import date

start = date(2024, 2, 1)
end = date(2024, 3, 1)
print((end - start).days)
```

```text
29
```

## Add days

```python
from datetime import date, timedelta

invoice = date(2024, 1, 25)
due = invoice + timedelta(days=30)
print(due, due.strftime("%A"))
while due.weekday() >= 5:
    due += timedelta(days=1)
print("pay by", due)
```

```text
2024-02-24 Saturday
pay by 2024-02-26
```

`weekday()` gives `5` for Saturday and `6` for Sunday.

## Read a date in another format

```python
from datetime import datetime

for text in ["24.12.2024", "31.02.2024"]:
    try:
        day = datetime.strptime(text, "%d.%m.%Y").date()
        print(day)
    except ValueError:
        print(text, "is not a date")
```

```text
2024-12-24
31.02.2024 is not a date
```

All codes are in [`datetime`](../library/datetime.md#formats).

## How old is somebody?

```python
from datetime import date


def age(born: date, today: date) -> int:
    years = today.year - born.year
    if (today.month, today.day) < (born.month, born.day):
        years -= 1
    return years


print(age(date(1990, 6, 15), date(2024, 6, 14)), age(date(1990, 6, 15), date(2024, 6, 15)))
```

```text
33 34
```

In your program, use `date.today()` for the second date.

## Show a length of time

```python
from datetime import timedelta


def shown(length: timedelta) -> str:
    minutes = int(length.total_seconds()) // 60
    return f"{minutes // 60} h {minutes % 60:02} min"


print(shown(timedelta(hours=27, minutes=5)))
```

```text
27 h 05 min
```

## The first day of each month

```python
from datetime import date

for month in range(1, 4):
    first = date(2024, month, 1)
    print(first.strftime("%b %d is a %A"))
```

```text
Jan 01 is a Monday
Feb 01 is a Thursday
Mar 01 is a Friday
```
