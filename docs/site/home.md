# Programs on the home page

`check_examples.py` runs these too.

## A program

```python
menu = {"tea": 2.5, "cake": 4.0, "soup": 6.5}


def total(order: list[str]) -> float:
    return sum(menu[item] for item in order)


order = ["tea", "soup", "tea"]
print(f"{len(order)} items: {total(order):.2f}")
```

```text
3 items: 11.50
```

## A mistake

```python
menu = {"tea": 2.5, "cake": 4.0, "soup": 6.5}


def total(order: list[str]) -> float:
    return sum(menu[item] for item in order)


print(total("tea"))
```

```text
error: expected `list[str]`, got `str`
  --> example.rat:8:13
   |
 8 | print(total("tea"))
   |             ^^^^^
```

## Four threads

```python
def primes(start: int, stop: int) -> int:
    return sum(1 for n in range(start, stop)
               if all(n % d for d in range(2, int(n ** 0.5) + 1)))


def main():
    parts = [(2, 250), (250, 500), (500, 750), (750, 1000)]
    tasks = [spawn(primes, a, b) for a, b in parts]
    print("primes below 1000:", sum(t.join() for t in tasks))
```

```text
primes below 1000: 168
```
