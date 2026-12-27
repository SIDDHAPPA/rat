
// ---- Exact sums, for `import statistics` ----

/// A sum of floats that keeps what rounding would lose.
#[derive(Clone, Copy)]
struct RatExact(f64, f64);

impl RatExact {
    fn add(self, x: f64) -> Self {
        let sum = self.0 + x;
        let part = sum - self.0;
        let lost = (self.0 - (sum - part)) + (x - part) + self.1;
        let total = sum + lost;
        Self(total, lost - (total - sum))
    }

    fn plus(self, other: Self) -> Self {
        self.add(other.0).add(other.1)
    }

    fn product(a: f64, b: f64) -> Self {
        Self(a * b, a.mul_add(b, -(a * b)))
    }

    fn times(self, x: f64) -> Self {
        Self::product(self.0, x).add(self.1 * x)
    }

    fn square(self) -> Self {
        Self::product(self.0, self.0).add(2.0 * self.0 * self.1)
    }

    fn over(self, x: f64) -> f64 {
        let first = self.0 / x;
        let rest = self.plus(Self::product(first, x).times(-1.0));
        first + rest.0 / x
    }
}

fn rat_stat_mean(xs: Vec<f64>) -> f64 {
    let sum = xs.iter().fold(RatExact(0.0, 0.0), |s, x| s.add(*x));
    if sum.0.is_finite() { sum.over(xs.len() as f64) } else { xs.iter().sum::<f64>() / xs.len() as f64 }
}

/// The sum of the squared distances from the mean, divided by `by`.
fn rat_stat_variance(xs: Vec<f64>, by: f64) -> f64 {
    let n = xs.len() as f64;
    // Near the mean, the squares lose less.
    let middle = rat_stat_mean(xs.clone());
    let zero = RatExact(0.0, 0.0);
    let (sum, squares) = xs.iter().fold((zero, zero), |(sum, squares), x| {
        let d = RatExact(0.0, 0.0).add(*x).add(-middle);
        (sum.plus(d), squares.plus(d.square()))
    });
    squares.times(n).plus(sum.square().times(-1.0)).over(n * by)
}
