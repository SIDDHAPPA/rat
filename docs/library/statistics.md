# statistics

Averages, and how far numbers are spread. The functions that calculate take a list of `float` or `int`. If there are not enough numbers, they raise `StatisticsError`, which is a `ValueError`.

```python
import statistics

minutes = [12.0, 15.0, 11.0, 40.0]
print(statistics.mean(minutes), statistics.median(minutes))
```

```text
19.5 13.5
```

The median tells more here: one slow day moves the average, but not the middle.

## Averages

### `mean(data: list[float]) -> float`

The average. For a list of `int`, a whole result is an `int`, as in Python: `mean([1, 3])` is `2`, and `mean([1, 2])` is `1.5`. The type is then `int | float`. The same holds for `median`, `variance` and `pvariance`. In Rat 1.1.0 and older, the result was always a `float`.

### `fmean(data: list[float]) -> float`

The same as `mean`, but always a `float`.

### `geometric_mean(data: list[float]) -> float`

The average for things that multiply, such as growth.

### `median(data: list[float]) -> float`

The value in the middle. For an even number of values, the average of the two in the middle.

### `median_low(data: list[T]) -> T`

### `median_high(data: list[T]) -> T`

The lower or higher one of the two in the middle, so always a value from the data.

### `mode(data: list[T]) -> T`

The value that occurs most. It takes `int`, `str` and other types that can be the key of a dict, but not `float`.

### `multimode(data: list[T]) -> list[T]`

All values that occur most.

```python
import statistics

print(statistics.median([1.0, 2.0, 3.0, 4.0]), statistics.median_low([1, 2, 3, 4]), statistics.median_high([1, 2, 3, 4]))
print(statistics.mode(["a", "b", "a"]), statistics.multimode([1, 1, 2, 2, 3]))
print(round(statistics.geometric_mean([1.0, 4.0]), 6))
```

```text
2.5 2 3
a [1, 2]
2.0
```

## Spread

### `stdev(data: list[float]) -> float`

The standard deviation, if the data is a sample of something larger. Needs two values.

### `pstdev(data: list[float]) -> float`

The standard deviation, if the data is everything there is.

### `variance(data: list[float]) -> float`

### `pvariance(data: list[float]) -> float`

The variance: the square of the standard deviation.

```python
import statistics

data = [2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0]
print(statistics.pstdev(data), statistics.pvariance(data), round(statistics.stdev(data), 3))
```

```text
2.0 4.0 2.138
```
