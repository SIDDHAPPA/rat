# argparse

Reads the arguments of a command-line program, checks them, and writes the `--help` page. For more programs, see [Write a command-line program](../guides/command-line.md).

> **Note:** this needs a version of Rat newer than 1.0.5. `rat --version` shows yours.

```python
# file: greet.rat
import argparse

parser = argparse.ArgumentParser(description="Greets people.")
parser.add_argument("name", help="who to greet")
parser.add_argument("-n", "--times", type=int, default=1, help="how often (default: %(default)s)")
parser.add_argument("--loud", action="store_true", help="in capitals")
args = parser.parse_args()
text = f"Hello {args.name}"
for _ in range(args.times):
    print(text.upper() if args.loud else text)
```

```bash
rat run greet.rat Ann --times 2 --loud
rat run greet.rat --help
```

A wrong argument shows a message and ends the program with the status 2, as in Python.

**Each argument has a type.** Rat finds it out from `type`, `action`, `nargs` and `default` before the program runs. So `args.tmies` is a compile error, and so is `args.port + 1` if `--port` has no default and could be None.

## ArgumentParser

### `ArgumentParser(prog=None, usage=None, description=None, epilog=None, parents=[], formatter_class=..., add_help=True, allow_abbrev=True)`

`description` and `epilog` are shown above and below the arguments. `parents` are parsers made with `add_help=False`, whose arguments this one gets too.

`formatter_class` can be `ArgumentDefaultsHelpFormatter` (shows the defaults), `RawDescriptionHelpFormatter` or `RawTextHelpFormatter` (keep your line ends).

| | |
|---|---|
| `add_argument(...)` | see below |
| `parse_args(args=None)` | reads `sys.argv`, or a list for a test |
| `parse_known_args(args=None)` | gives `(args, rest)`; the rest is a list of what it doesn't know |
| `error(message)` | shows the usage and a message, and ends the program with 2 |
| `exit(status=0, message=None)` | ends the program |
| `print_help()`, `print_usage()`, `format_help()`, `format_usage()` | the texts |
| `set_defaults(name=value)` | a value that isn't on the command line |
| `add_argument_group(title, description)` | a part of the help with its own title |
| `add_mutually_exclusive_group(required=False)` | only one of its arguments can be given |
| `add_subparsers(...)` | commands, see below |

## add_argument

A name without `-` is a position, such as `"file"`. Names with `-` are an option: `"-v", "--verbose"`.

| | |
|---|---|
| `type` | `int`, `float`, `Path`, an enum, or a function that takes a text |
| `default` | the value if it isn't given; without one, it is None |
| `choices` | the values that are allowed |
| `required=True` | an option that must be given |
| `nargs` | how many: `2`, `"?"` (one or none), `"*"` (any), `"+"` (one or more), `argparse.REMAINDER` (all that follow) |
| `const` | the value for `nargs="?"` if only the name is given |
| `action` | see below |
| `help`, `metavar` | texts for the help; `help=argparse.SUPPRESS` hides it |
| `dest` | another name for `args` |

| `action` | Does |
|---|---|
| `"store"` | keeps the value (the default) |
| `"store_true"`, `"store_false"` | a switch |
| `argparse.BooleanOptionalAction` | a switch with `--name` and `--no-name` |
| `"count"` | how often it was given, such as `-vvv` |
| `"append"`, `"extend"` | collects the values of several uses in a list |
| `"store_const"`, `"append_const"` | keeps `const` |
| `"version"` | shows `version=` and ends |

```python
import argparse


def port(text: str) -> int:
    number = int(text)
    if not 0 < number < 65536:
        raise argparse.ArgumentTypeError(f"{number} is no port")
    return number


parser = argparse.ArgumentParser()
parser.add_argument("files", nargs="*")
parser.add_argument("--port", type=port, default=8000)
parser.add_argument("--tag", action="append")
parser.add_argument("-v", action="count", default=0)
args = parser.parse_args(["a.txt", "b.txt", "--port", "80", "--tag", "x", "-vv"])
print(args)
print(len(args.files), args.port + 1, args.v)
if args.tag is not None:
    print(args.tag[0])
```

```text
Namespace(files=['a.txt', 'b.txt'], port=80, tag=['x'], v=2)
2 81 2
x
```

If a function for `type` raises `ArgumentTypeError`, its message is shown. `ValueError` and `TypeError` show "invalid value".

## Commands

`add_subparsers` gives a program commands such as `todo add` and `todo list`. Each has its own parser. With `set_defaults(func=...)`, `args.func(args)` calls the function of the command that was used.

```python
import argparse


def add(args: argparse.Namespace) -> None:
    print("adding", args.title, "with level", args.level)


def show(args: argparse.Namespace) -> None:
    print("showing", "all" if args.all else "open", "tasks")


parser = argparse.ArgumentParser(prog="todo")
commands = parser.add_subparsers(dest="command", required=True)
p = commands.add_parser("add", help="add a task")
p.add_argument("title")
p.add_argument("--level", type=int, choices=[1, 2, 3], default=2)
p.set_defaults(func=add)
p = commands.add_parser("list", help="show the tasks", aliases=["ls"])
p.add_argument("--all", action="store_true")
p.set_defaults(func=show)

for words in [["add", "buy milk", "--level", "3"], ["ls", "--all"]]:
    args = parser.parse_args(words)
    args.func(args)
```

```text
adding buy milk with level 3
showing all tasks
```

An argument of another command isn't there: reading it raises `AttributeError`. `hasattr(args, "title")` and `getattr(args, "title", "")` work, with the name written out.

## Good to know

- **Names have to be written out.** `add_argument("--" + name)` in a loop is a compile error.
- **A default can only use** constants, functions and names of the whole file that never change; an `int`, `str` or other simple parameter of the function works too.
- **A `default`, `const` or `func` can't be a `lambda`.** Only `set_defaults` takes functions, made with `def`.
- **Lists of commands:** if `args.items.append(...)` is refused, store the list in a variable first.
- **`vars(args)`** gives a dict if one type fits all arguments. Otherwise, write the ones that you need: `{"port": args.port}`.

## Not included

Your own `Action` classes, `FileType`, `fromfile_prefix_chars`, `prefix_chars`, `argument_default`, `parse_args(namespace=...)`, `Namespace(...)` made by hand, and coloured help.
