# Test your code

A test is a function that uses your code and checks the result with `assert`.

## Write a test

Put your functions in one file:

```python
# file: prices.rat
def with_tax(price: float, rate: float = 0.2) -> float:
    if price < 0:
        raise ValueError("a price can't be negative")
    return round(price * (1 + rate), 2)
```

And the tests in another, whose name starts with `test_` or ends with `_test`:

```python
# file: test_prices.rat
from prices import with_tax


def test_usual_rate():
    assert with_tax(10.0) == 12.0


def test_other_rate():
    assert with_tax(10.0, rate=0.05) == 10.5


def test_free_things_stay_free():
    assert with_tax(0.0) == 0.0


def test_negative_price():
    try:
        with_tax(-1.0)
    except ValueError:
        return
    assert False, "should have raised ValueError"
```

## Run the tests

```bash
rat test
```

This finds all test files in the folder and in the ones below. Each function whose name starts with `test_` is a test. The last lines tell how many passed.

The code at the top level of a test file runs once before its tests, so they can share values such as `TODAY = date(2026, 12, 28)`. What is below `if __name__ == "__main__":` doesn't run. Up to Rat 1.0.4, only variables with a constant value are set.

To run one file:

```bash
rat test test_prices.rat
```

## What to test

- the usual case
- the edges: nothing, one item, zero, the largest value
- wrong input: does it raise the right exception?
- every mistake that you fixed, so that it doesn't come back

Compare calculated `float`s with [`math.isclose`](../library/math.md#isclose), not with `==`.

## Test every change on GitHub

`rat test` ends with a status that isn't `0` if a test fails, so other tools can use it. Save this as `.github/workflows/test.yml` in your repository:

```yaml
on: [push, pull_request]
jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: curl -fL https://github.com/SIDDHAPPA/rat/releases/latest/download/rat-linux-x64.tar.gz | tar xz -C ~/.cargo/bin rat
      - run: rat test
```
