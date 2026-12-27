# datetime

Dates, times, and the time between them. There are no time zones: `now()` gives the local time of the computer.

```python
from datetime import date, datetime, timedelta

party = date(2024, 12, 31)
print(party, party.strftime("%A, %d %B %Y"), (party - date(2024, 12, 1)).days)
start = datetime(2024, 5, 1, 22, 30)
print(start + timedelta(hours=3))
```

```text
2024-12-31 Tuesday, 31 December 2024 30
2024-05-02 01:30:00
```

## date

### `date(year: int, month: int, day: int)`

A day. Raises `ValueError` if there is no such day. It has the fields `year`, `month` and `day`.

### `date.today() -> date`

Today.

### `date.fromisoformat(text: str) -> date`

Reads a date such as `"2024-05-01"`.

### `date.weekday() -> int`

The day of the week. Monday is `0`, Sunday is `6`.

### `date.isoweekday() -> int`

The day of the week. Monday is `1`, Sunday is `7`.

### `date.isoformat() -> str`

The date as `"2024-05-01"`, the same as `str(d)`.

### `date.strftime(format: str) -> str`

The date in your own [format](#formats).

### `date.replace(year: int, month: int, day: int) -> date`

The same date with some parts changed. Give only those parts, by name.

### `date.toordinal() -> int`

### `date.fromordinal(n: int) -> date`

The number of days since the year 1, and back.

```python
from datetime import date

d = date.fromisoformat("2024-02-28")
print(d.year, d.month, d.day, d.weekday(), d.isoweekday(), d.replace(day=1), d.strftime("%d.%m.%y"))
try:
    date(2023, 2, 29)
except ValueError as e:
    print(e)
```

```text
2024 2 28 2 3 2024-02-01 28.02.24
day 29 must be in range 1..28 for month 2 in year 2023
```

## datetime

### `datetime(year: int, month: int, day: int, hour: int = 0, minute: int = 0, second: int = 0, microsecond: int = 0)`

A day and a time. It has a field for each of these names, and the methods of `date`.

### `datetime.now() -> datetime`

Now.

### `datetime.strptime(text: str, format: str) -> datetime`

Reads a date and time in your own [format](#formats). Raises `ValueError` if the text doesn't fit.

### `datetime.fromisoformat(text: str) -> datetime`

Reads a text such as `"2024-05-01 14:30"` or `"2024-05-01T14:30:00"`.

### `datetime.isoformat(sep: str = "T") -> str`

The date and time as `"2024-05-01T14:30:00"`.

### `datetime.date() -> date`

Only the day.

### `datetime.timestamp() -> float`

### `datetime.fromtimestamp(timestamp: float) -> datetime`

The seconds since 1970, and back.

```python
from datetime import datetime

t = datetime.strptime("01/05/2024 14:30", "%d/%m/%Y %H:%M")
print(t, t.hour, t.date(), t.isoformat(), t.replace(minute=0))
print(f"{t:%H:%M}", t < datetime(2025, 1, 1))
```

```text
2024-05-01 14:30:00 14 2024-05-01 2024-05-01T14:30:00 2024-05-01 14:00:00
14:30 True
```

## timedelta

### `timedelta(days: float = 0, seconds: float = 0, microseconds: float = 0, milliseconds: float = 0, minutes: float = 0, hours: float = 0, weeks: float = 0)`

A length of time. Give the parts by name. It has the fields `days`, `seconds` and `microseconds`.

### `timedelta.total_seconds() -> float`

The whole length in seconds. The field `seconds` is only the part that is left after full days.

```python
from datetime import datetime, timedelta

planned = datetime(2024, 5, 1, 7, 30)
real = datetime(2024, 5, 2, 9, 0)
late = real - planned
print(late, late.days, late.seconds, late.total_seconds() / 3600)
print(timedelta(minutes=90) * 2, timedelta(hours=1) > timedelta(minutes=59))
shift = timedelta(hours=6)
print(timedelta(days=1) / shift)
```

```text
1 day, 1:30:00 1 5400 25.5
3:00:00 True
4.0
```

| Expression | Gives |
|---|---|
| date − date | `timedelta` |
| date + `timedelta`, date − `timedelta` | date |
| `timedelta` + or − `timedelta` | `timedelta` |
| `timedelta` `*` or `/` number | `timedelta` |
| `<` `==` and the others | dates with dates, lengths with lengths |

When you subtract two dates, or divide two lengths, store the left side in a variable first if both are new objects. Rat tells you when it needs this.

## Formats

For `strftime`, `strptime`, and f-strings such as `f"{t:%H:%M}"`:

| Code | Meaning | Example |
|---|---|---|
| `%Y` `%y` | year | `2024` `24` |
| `%m` `%B` `%b` | month | `05` `May` `May` |
| `%d` | day | `01` |
| `%A` `%a` | day of the week | `Wednesday` `Wed` |
| `%H` `%M` `%S` | hour, minute, second | `14` `30` `00` |
| `%I` `%p` | hour from 1 to 12, `AM` or `PM` | `02` `PM` |
| `%f` | microseconds | `000000` |
| `%j` | day of the year | `122` |
| `%%` | a percent sign | `%` |

```python
from datetime import datetime

t = datetime(2024, 5, 1, 14, 30)
print(t.strftime("%Y %y | %m %B %b | %d | %A %a | %H %M %S | %I %p | %f | %j | %%"))
```

```text
2024 24 | 05 May May | 01 | Wednesday Wed | 14 30 00 | 02 PM | 000000 | 122 | %
```
