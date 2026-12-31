# random

Numbers and choices by chance, for games, tests and simulations.

```python
import random

random.seed(7)
rolls = [random.randint(1, 6) for _ in range(1000)]
print(min(rolls), max(rolls), 3.0 < sum(rolls) / 1000 < 4.0)
```

```text
1 6 True
```

> **Careful:** don't use this module for passwords or keys. Its numbers can be predicted.

### `seed(a: int = None) -> None`

Starts the numbers at a fixed point, so that every run gives the same ones. Without calling it, every run is different.

## Numbers

### `random() -> float`

A number from `0.0` up to, but not including, `1.0`.

### `randint(a: int, b: int) -> int`

A whole number from `a` to `b`, including both.

### `randrange(start: int, stop: int = None, step: int = 1) -> int`

One of the numbers that `range` with the same arguments gives.

### `uniform(a: float, b: float) -> float`

A number between `a` and `b`.

### `gauss(mu: float = 0.0, sigma: float = 1.0) -> float`

A number around `mu`, spread like a bell curve with the standard deviation `sigma`.

### `expovariate(lambd: float = 1.0) -> float`

A waiting time, if something happens `lambd` times per unit of time on average.

```python
import random

print(0.0 <= random.random() < 1.0, 1 <= random.randint(1, 6) <= 6)
print(random.randrange(0, 100, 10) % 10, 2.0 <= random.uniform(2.0, 3.0) <= 3.0)
```

```text
True True
0 True
```

## Choices

### `choice(items: list[T]) -> T`

One item. Raises `IndexError` for an empty list.

### `choices(items: list[T], weights: list[float] = None, k: int = 1) -> list[T]`

Several items; the same one can come up again. An item with a higher weight comes up more often.

### `sample(items: list[T], k: int) -> list[T]`

Several different items.

### `shuffle(items: list[T]) -> None`

Mixes the list itself.

```python
import random

cards = ["ace", "king", "queen"]
print(random.choice(cards) in cards, len(random.choices(cards, k=5)), len(set(random.sample(cards, 2))))
print(random.choices(["yes", "no"], weights=[1.0, 0.0], k=3))
random.shuffle(cards)
print(sorted(cards))
```

```text
True 5 2
['yes', 'yes', 'yes']
['ace', 'king', 'queen']
```

## Several generators

### `Random(seed: int = None)`

A generator of its own, with all the methods above. Others don't change its numbers, and for the same seed, they are the same as in Python. It needs a Rat newer than 1.1.0.

```python
from random import Random

dice = Random(7)
print([dice.randint(1, 6) for _ in range(5)], round(dice.random(), 4))
```

```text
[3, 2, 4, 6, 1] 0.0724
```

The functions of the module, such as `random.seed(7)` and `random.random()`, are faster and give other numbers than Python for the same seed.
