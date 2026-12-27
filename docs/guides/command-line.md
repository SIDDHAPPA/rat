# Write a command-line program

## Take arguments

`sys.argv` has the arguments as texts. Position `0` is the program itself.

```python
# file: repeat.rat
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
rat run repeat.rat hello 2
```

Messages about mistakes go to `sys.stderr`, so they don't end up in a file when somebody writes `> out.txt`. The status `2` tells other programs that the arguments were wrong; `0` means that all went well.

## Take options

A small function is enough for options such as `--loud` and `--times=3`:

```python
class Options:
    loud: bool = False
    times: int = 1
    names: list[str] = []


def parse(args: list[str]) -> Options:
    options = Options()
    for arg in args:
        if arg == "--loud":
            options.loud = True
        elif arg.startswith("--times="):
            options.times = int(arg.removeprefix("--times="))
        elif arg.startswith("-"):
            raise ValueError(f"unknown option {arg}")
        else:
            options.names.append(arg)
    return options


o = parse(["--loud", "ann", "--times=2", "bob"])
for name in o.names:
    print(" ".join([name.upper() if o.loud else name] * o.times))
```

```text
ANN ANN
BOB BOB
```

In a real program, call it with `sys.argv[1:]`.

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
./repeat hello 2
```
