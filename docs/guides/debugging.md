# Find a bug with the debugger

`rat debug` runs a program line by line and shows its variables. Save this as `prices.rat`:

> **Note:** this needs Rat 1.1.0 or newer. `rat --version` shows yours.

```python
def total(prices: list[int], discount: int) -> int:
    result = 0
    for p in prices:
        result += p
    return result - discount


print(total([10, 20], 5))
```

```text
25
```

Start it and stop where the function ends:

```text
$ rat debug prices.rat
Rat debugger. `h` shows the commands.
prices.rat:8 in <module>
->    8 | print(total([10, 20], 5))
(rat) b 5
Breakpoint at prices.rat:5
(rat) c
prices.rat:5 in total
->    5 |     return result - discount
(rat) v
prices = [10, 20]
discount = 5
p = 20
result = 30
(rat) q
```

| Command | What it does |
|---|---|
| `n` | go to the next line of this function |
| `s` | go to the next line, also into a function that is called |
| `o` | go on until this function ends |
| `c` | go on until the next breakpoint |
| `b 12` | stop at line 12; `b util.rat:12` for another file; `b` shows all |
| `clear 12` | remove that breakpoint |
| `v` | show all variables |
| `p x` | show the variable `x` |
| `w` | show the calls that led here |
| `u`, `d` | look at the function that called this one, and go back |
| `l` | show the lines around this one |
| `q` | end the program |

An empty line does the last command again.

## Stop from inside the program

`breakpoint()` opens the debugger at that line, also under `rat run`, as in Python. So it can wait for the case that you are after. Take it out again when you are done.

<!-- skip -->
```python
if p < 0:
    breakpoint()
```

## In VS Code

With the [extension](../13-tools-and-rust.md#editors), click left of a line number to set a breakpoint and press F5. Variables, calls and the buttons for each step work as usual. Other editors that speak the Debug Adapter Protocol can start `rat dap`.

## Good to know

- A program runs slower in the debugger. `rat run` and `rat build` aren't affected.
- `p` shows variables by name. It doesn't calculate: write `x = a + b` in the program to see a sum.
- For a quick look, [`print(f"{x=}")`](../06-text.md) is often enough. For checks that stay, write a [test](testing.md).
