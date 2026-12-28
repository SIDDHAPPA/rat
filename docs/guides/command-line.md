# Write a command-line program

## Take arguments and options

[`argparse`](../library/argparse.md) reads the arguments, checks them, and writes a help page.

> **Note:** this needs a version of Rat newer than 1.0.5. `rat --version` shows yours. With an older one, use [`sys.argv`](#without-argparse).

```python
# file: repeat.rat
import argparse

parser = argparse.ArgumentParser(description="Prints a text several times.")
parser.add_argument("text", help="what to print")
parser.add_argument("-t", "--times", type=int, default=1, help="how often (default: %(default)s)")
parser.add_argument("--loud", action="store_true", help="in capitals")
args = parser.parse_args()
for _ in range(args.times):
    print(args.text.upper() if args.loud else args.text)
```

```bash
rat run repeat.rat hello --times 2 --loud
rat run repeat.rat --help
```

Rat knows the types: `args.times` is an `int`, and a typo such as `args.tmies` is found before the program runs. For commands such as `todo add`, see [Commands](../library/argparse.md#commands).

## Run other programs

[`subprocess`](../library/subprocess.md) runs a command and gives its output:

```python
import subprocess


def branch() -> str | None:
    r = subprocess.run(["git", "branch", "--show-current"], capture_output=True, text=True)
    return r.stdout.strip() if r.returncode == 0 else None


print(branch() or "not a git folder")
```

This needs a version of Rat newer than 1.0.5, too.

## Without argparse

`sys.argv` has the arguments as texts. Position `0` is the program itself.

```python
# file: repeat2.rat
import sys


def main():
    if len(sys.argv) != 3:
        print("usage: repeat TEXT TIMES", file=sys.stderr)
        sys.exit(2)
    text = sys.argv[1]
    try:
        times = int(sys.argv[2])
    except ValueError:
        print(f"TIMES must be a number, not {sys.argv[2]!r}", file=sys.stderr)
        sys.exit(2)
    for _ in range(times):
        print(text)
```

```bash
rat run repeat2.rat hello 2
```

Messages about mistakes go to `sys.stderr`, so they don't end up in a file when somebody writes `> out.txt`. The status `2` tells other programs that the arguments were wrong; `0` means that all went well.

## Ask a question

```python
def ask_number(question: str) -> int:
    while True:
        answer = input(question)
        if answer.strip().isdigit():
            return int(answer)
        print("Please type a number.")


print(ask_number("How many? ") * 2)
```

## Read input from another program

With `|`, a program gets the output of another one as its input:

```python
# file: longest.rat
import sys

longest = ""
for line in sys.stdin:
    line = line.rstrip("\n")
    if len(line) > len(longest):
        longest = line
print(longest)
```

```bash
cat names.txt | rat run longest.rat
```

## Give it to somebody

`rat build` makes one file that runs without Rat, on computers of the same kind:

```bash
rat build repeat.rat -o repeat
./repeat hello --times 2
```
