# Questions and answers

## About Rat

### Is Rat the same as Python?

No. It has Python's syntax, and many simple programs print the same in both. But Rat checks types before running, needs types for parameters, and uses [Python packages](guides/python-packages.md) only through a Python next to it. See [Differences from Python](15-differences-from-python.md).

### Can I use numpy, requests or Django?

NumPy, yes: Rat has [its own `numpy`](library/numpy.md). `import numpy as np` is enough, and no Python is needed.

Many other packages work as well: `rat add --python pandas`, then `import pandas as pd`. For those, Python has to be installed, because the package still runs in Python. See [Use Python packages](guides/python-packages.md).

Packages that call your functions, such as Django, don't work. For `requests`, Rat has [a module of its own](library/requests.md) that needs no Python. You can also use [Rust crates](13-tools-and-rust.md#using-rust-crates) with simple functions.

### Do I need to know Rust?

No. Rat uses the Rust compiler in the background, so it has to be installed, but you never have to look at it.

### How fast is it?

In our ten benchmark programs, Rat was between 3 and 59 times as fast as Python. They mostly calculate. A program that mostly waits for files or the network won't get much faster. The numbers are on the [home page](README.md).

### What can I build with it?

Programs for the command line, for calculating, for working with text and files, for [getting data from the internet](guides/internet.md), and small [web pages](guides/web.md). There is nothing yet for windows or databases.

## Install and run

### Which computers does it run on?

There are ready-made programs for Macs with Apple silicon, for Linux, and for Windows on Intel or AMD. On other computers, [build it yourself](01-getting-started.md#install).

### Why does the first run take longer?

Rat compiles the program first, which takes about a second. It keeps the result, so the next run starts at once, until you change the file.

### Does somebody need Rat to run my program?

No. `rat build file.rat -o name` makes a program that runs by itself, on the same kind of computer.

### How do I update Rat?

Run the [install command](01-getting-started.md#install) again. `rat --version` shows what you have.

### The terminal says "command not found: rat"

`rat` is in `~/.cargo/bin`. The Rust installer adds this folder to your `PATH`, but only for new terminals: close the terminal and open a new one.

## The language

### Why do I have to write types?

Only for parameters, and for empty lists and dicts whose type isn't clear. Everything else is found by Rat. In return, many mistakes show up before the program runs.

### Why does Rat refuse `b = a` with a list?

It doesn't, unless your program changes one and then reads the other. In Python that would show the change; in Rat, `b` is a copy. Rather than give another result, Rat asks you to decide. See [Two names for one object](15-differences-from-python.md#two-names-for-one-object).

### What happens with very large numbers?

An `int` has 64 bits. If a result doesn't fit, the program raises `OverflowError`; it never goes on with a wrong number.

If your program needs larger numbers, run it with `rat run --big-ints app.rat`. An `int` then has any size, as in Python. See [whole numbers of any size](library/numbers.md#whole-numbers-of-any-size).

### Do I have to free memory?

No, and there is no garbage collector either. Memory is freed when it is no longer needed. The one exception: [nodes that point at each other in a circle](15-differences-from-python.md#nodes-are-shared) stay until the program ends.

## Help

### I found a mistake in Rat

Please [report it](https://github.com/SIDDHAPPA/rat/issues), with the smallest program that shows it, what you expected, and what `rat --version` prints.

### Is there support for my editor?

There is an extension for VS Code. Other editors can use `rat lsp`. See [Editors](13-tools-and-rust.md#editors).
