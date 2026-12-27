# 1. Getting started

## Install

Rat needs the Rust compiler. Install it from [rustup.rs](https://rustup.rs). On Windows, it also installs the C++ Build Tools from Microsoft, which Rust needs. Then run the command for your computer.

Mac with Apple silicon:

```bash
curl -fL https://github.com/SIDDHAPPA/rat/releases/latest/download/rat-macos-arm64.tar.gz | tar xz -C ~/.cargo/bin rat
```

Linux on Intel or AMD:

```bash
curl -fL https://github.com/SIDDHAPPA/rat/releases/latest/download/rat-linux-x64.tar.gz | tar xz -C ~/.cargo/bin rat
```

Linux on ARM:

```bash
curl -fL https://github.com/SIDDHAPPA/rat/releases/latest/download/rat-linux-arm64.tar.gz | tar xz -C ~/.cargo/bin rat
```

Windows, in PowerShell:

```bash
curl.exe -fLO https://github.com/SIDDHAPPA/rat/releases/latest/download/rat-windows-x64.zip
tar -xf rat-windows-x64.zip -C $HOME\.cargo\bin rat.exe
```

This puts `rat` next to the Rust tools, in `~/.cargo/bin`. To update Rat later, run the same command again.

On other computers, such as a Mac with an Intel processor, build it yourself:

```bash
git clone https://github.com/SIDDHAPPA/rat.git
cd rat
cargo install --path .
```

Check that it works:

```bash
rat --version
```

## Your first program

Save this as `hello.rat`:

```python
def main():
    name = "Rat"
    print(f"Hello from {name}!")
```

```text
Hello from Rat!
```

Run it:

```bash
rat run hello.rat
```

The first run compiles the program, which takes about a second. After that it starts at once, until you change the file.

To get a program that runs without Rat installed, build it:

```bash
rat build hello.rat -o hello
./hello
```

On Windows, the program is called `hello.exe`.

## Where a program starts

There are two ways to write a program.

**With a `main` function.** If the file has only functions, classes, imports and constants, Rat runs `main()`:

```python
GREETING = "Good morning"


def greet(name: str) -> str:
    return f"{GREETING}, {name}"


def main():
    print(greet("Ada"))
```

```text
Good morning, Ada
```

**As a script.** If the file has other code at the top level, that code runs from top to bottom. Then `main()` runs only if you call it:

```python
def double(n: int) -> int:
    return n * 2


for i in range(3):
    print(double(i))
```

```text
0
2
4
```

Python's `if __name__ == "__main__":` works too:

```python
def main():
    print("started")


if __name__ == "__main__":
    main()
```

```text
started
```

## Arguments from the command line

Everything after the file name goes to the program. `sys.argv[0]` is the program itself.

```python
import sys


def main():
    if len(sys.argv) < 2:
        print("usage: rat run example.rat NAME")
        sys.exit(0)
    print(f"Hello, {sys.argv[1]}")
```

```text
usage: rat run example.rat NAME
```

## When something is wrong

Rat checks the whole program before it runs, and shows where the problem is:

```python
def main():
    count = 3
    print("Total: " + count)
```

```text
error: can't add `str` and `int`
  --> example.rat:3:11
   |
 3 |     print("Total: " + count)
   |           ^^^^^^^^^^^^^^^^^
   = help: convert with str(...)
```

Use `rat check hello.rat` to look for errors without running the program.

## Layout

- Blocks are marked by indentation, as in Python. Use four spaces.
- `#` starts a comment.
- A text at the start of a function or class describes it, and has no effect.
- A line can go on inside `()`, `[]` or `{}`, or after a `\`.

Next: [Values, variables and operators](02-basics.md)
