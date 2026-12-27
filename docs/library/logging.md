# logging

Messages about what a program does, with a level that tells how important they are. They go to the error output or to a file, so they don't mix with the result.

```python
import logging

logging.basicConfig(level=logging.INFO, format="%(levelname)s %(message)s")
logging.info("reading %s", "shop.csv")
logging.debug("this is not shown")
logging.warning("%d lines skipped", 3)
```

```text
INFO reading shop.csv
WARNING 3 lines skipped
```

## Levels

| Level | Use it for | Number |
|---|---|---|
| `DEBUG` | details for finding a mistake | 10 |
| `INFO` | what is going on | 20 |
| `WARNING` | something odd, but the program goes on | 30 |
| `ERROR` | something didn't work | 40 |
| `CRITICAL` | the program can't go on | 50 |

Messages below the chosen level aren't shown. Without `basicConfig`, that level is `WARNING`.

## Set up

### `basicConfig(level: int = WARNING, format: str, datefmt: str, filename: str, force: bool = False) -> None`

Call it once, at the start of the program. With `filename`, messages are added to that file.

| In `format` | Stands for |
|---|---|
| `%(message)s` | the message |
| `%(levelname)s` | the level |
| `%(name)s` | the name of the logger |
| `%(asctime)s` | the date and time, in the form `datefmt` |

## Write messages

### `debug(message: str, *args) -> None`

### `info(message: str, *args) -> None`

### `warning(message: str, *args) -> None`

### `error(message: str, *args) -> None`

### `critical(message: str, *args) -> None`

`%s` and `%d` in the message are replaced by the arguments.

### `log(level: int, message: str, *args) -> None`

The same, with the level as a number.

### `exception(message: str, *args) -> None`

Like `error`, for use in an `except` block.

## Loggers

### `getLogger(name: str = "root") -> Logger`

A logger with a name, for one part of the program. It has the same functions as methods, and also `setLevel` and `isEnabledFor`.

```python
import logging

logging.basicConfig(format="%(name)s: %(message)s")
log = logging.getLogger("shop.db")
log.setLevel(logging.INFO)
log.info("connected")
```

```text
shop.db: connected
```
