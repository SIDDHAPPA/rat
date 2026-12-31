//! `np.random`: the same numbers as NumPy for the same seed.

use crate::ziggurat::*;

enum Bits { Pcg { state: u128, inc: u128, half: Option<u32> }, Mt { key: Box<[u32; 624]>, at: usize } }

pub struct Rng { bits: Bits, gauss: Option<f64> }

const PCG: u128 = 0x2360ed051fc65da44385df649fccf645;

/// Numbers that differ from run to run.
fn any_seed() -> Vec<u32> {
    use std::hash::{BuildHasher, Hasher};
    (0..2).flat_map(|_| {
        let x = std::collections::hash_map::RandomState::new().build_hasher().finish();
        [x as u32, (x >> 32) as u32]
    }).collect()
}

/// NumPy's `SeedSequence`: spreads the seed over `n` numbers.
fn spread(seed: &[u32], n: usize) -> Vec<u64> {
    let mut hash = 0x43b0d7e5u32;
    let mut mix_in = |x: u32| {
        let x = x ^ hash;
        hash = hash.wrapping_mul(0x931e8875);
        let x = x.wrapping_mul(hash);
        x ^ (x >> 16)
    };
    let mix = |x: u32, y: u32| {
        let r = x.wrapping_mul(0xca01f9dd).wrapping_sub(y.wrapping_mul(0x4973f715));
        r ^ (r >> 16)
    };
    let mut pool = [0u32; 4];
    for (i, p) in pool.iter_mut().enumerate() {
        *p = mix_in(seed.get(i).copied().unwrap_or(0));
    }
    for from in 0..4 {
        for to in 0..4 {
            if from != to { pool[to] = mix(pool[to], mix_in(pool[from])); }
        }
    }
    for x in seed.iter().skip(4) {
        for p in pool.iter_mut() { *p = mix(*p, mix_in(*x)); }
    }
    let mut hash = 0x8b51f9ddu32;
    let words: Vec<u32> = (0..2 * n).map(|i| {
        let x = pool[i % 4] ^ hash;
        hash = hash.wrapping_mul(0x58f38ded);
        let x = x.wrapping_mul(hash);
        x ^ (x >> 16)
    }).collect();
    words.chunks(2).map(|w| w[0] as u64 | (w[1] as u64) << 32).collect()
}

fn words(mut x: u64) -> Vec<u32> {
    let mut out = vec![x as u32];
    x >>= 32;
    if x > 0 { out.push(x as u32); }
    out
}

impl Rng {
    pub fn new(seeds: Option<&[u64]>) -> Rng {
        let s = spread(&seeds.map_or_else(any_seed, |s| s.iter().flat_map(|x| words(*x)).collect()), 4);
        let join = |a: u64, b: u64| (a as u128) << 64 | b as u128;
        let inc = join(s[2], s[3]) << 1 | 1;
        let state = inc.wrapping_add(join(s[0], s[1])).wrapping_mul(PCG).wrapping_add(inc);
        Rng { bits: Bits::Pcg { state, inc, half: None }, gauss: None }
    }
    /// The older generator, for `np.random.seed` and the functions of the module.
    pub fn old(seed: Option<u32>) -> Rng {
        let mut key = Box::new([0u32; 624]);
        key[0] = seed.unwrap_or_else(|| any_seed()[0]);
        for i in 1..624 {
            key[i] = 1812433253u32.wrapping_mul(key[i - 1] ^ (key[i - 1] >> 30)).wrapping_add(i as u32);
        }
        Rng { bits: Bits::Mt { key, at: 624 }, gauss: None }
    }
    pub fn is_old(&self) -> bool { matches!(self.bits, Bits::Mt { .. }) }
    fn u32(&mut self) -> u32 {
        if let Bits::Pcg { half, .. } = &mut self.bits {
            if let Some(x) = half.take() {
                return x;
            }
            let x = self.u64();
            if let Bits::Pcg { half, .. } = &mut self.bits { *half = Some((x >> 32) as u32); }
            return x as u32;
        }
        let Bits::Mt { key, at } = &mut self.bits else { return 0 };
        if *at == 624 {
            for i in 0..624 {
                let y = key[i] & 0x8000_0000 | key[(i + 1) % 624] & 0x7fff_ffff;
                key[i] = key[(i + 397) % 624] ^ (y >> 1) ^ if y & 1 == 1 { 0x9908_b0df } else { 0 };
            }
            *at = 0;
        }
        let mut y = key[*at];
        *at += 1;
        y ^= y >> 11;
        y ^= y << 7 & 0x9d2c_5680;
        y ^= y << 15 & 0xefc6_0000;
        y ^ (y >> 18)
    }
    fn u64(&mut self) -> u64 {
        if let Bits::Pcg { state, inc, .. } = &mut self.bits {
            *state = state.wrapping_mul(PCG).wrapping_add(*inc);
            return ((*state >> 64) as u64 ^ *state as u64).rotate_right((*state >> 122) as u32);
        }
        let high = self.u32() as u64;
        high << 32 | self.u32() as u64
    }
    pub fn float(&mut self) -> f64 {
        if self.is_old() {
            let (a, b) = ((self.u32() >> 5) as f64, (self.u32() >> 6) as f64);
            return (a * 67108864.0 + b) / 9007199254740992.0;
        }
        (self.u64() >> 11) as f64 * (1.0 / 9007199254740992.0)
    }
    /// A number from 0 to `most`, by leaving out those that are too large.
    fn masked(&mut self, most: u64) -> u64 {
        if most == 0 { return 0; }
        let mask = u64::MAX >> most.leading_zeros();
        loop {
            let x = if most <= u32::MAX as u64 { self.u32() as u64 } else { self.u64() } & mask;
            if x <= most { return x; }
        }
    }
    /// The same with Lemire's method.
    fn below(&mut self, most: u64) -> u64 {
        if most == 0 { return 0; }
        if most == u64::MAX { return self.u64(); }
        if most == u32::MAX as u64 { return self.u32() as u64; }
        if most < u32::MAX as u64 {
            let n = most as u32 + 1;
            let mut m = self.u32() as u64 * n as u64;
            if (m as u32) < n {
                let limit = (u32::MAX - most as u32) % n;
                while (m as u32) < limit { m = self.u32() as u64 * n as u64; }
            }
            return m >> 32;
        }
        let n = most + 1;
        let mut m = self.u64() as u128 * n as u128;
        if (m as u64) < n {
            let limit = (u64::MAX - most) % n;
            while (m as u64) < limit { m = self.u64() as u128 * n as u128; }
        }
        (m >> 64) as u64
    }
    /// A whole number from 0 to `most`.
    pub fn whole(&mut self, most: u64) -> u64 { if self.is_old() { self.masked(most) } else { self.below(most) } }
    pub fn normal(&mut self) -> f64 {
        if self.is_old() {
            if let Some(x) = self.gauss.take() { return x; }
            loop {
                let (a, b) = (2.0 * self.float() - 1.0, 2.0 * self.float() - 1.0);
                let r = a * a + b * b;
                if r < 1.0 && r != 0.0 {
                    let f = (-2.0 * r.ln() / r).sqrt();
                    self.gauss = Some(f * a);
                    return f * b;
                }
            }
        }
        const R: f64 = 3.654_152_885_361_009;
        loop {
            let r = self.u64();
            let i = (r & 0xff) as usize;
            let r = r >> 8;
            let size = (r >> 1) & 0x000f_ffff_ffff_ffff;
            let x = size as f64 * f64::from_bits(WI[i]);
            let x = if r & 1 == 1 { -x } else { x };
            if size < KI[i] { return x; }
            if i == 0 {
                loop {
                    let a = -(1.0 / R) * (-self.float()).ln_1p();
                    let b = -(-self.float()).ln_1p();
                    if b + b > a * a { return if (size >> 8) & 1 == 1 { -(R + a) } else { R + a }; }
                }
            }
            let (f, g) = (f64::from_bits(FI[i - 1]), f64::from_bits(FI[i]));
            if (f - g) * self.float() + g < (-0.5 * x * x).exp() { return x; }
        }
    }
    pub fn exponential(&mut self) -> f64 {
        if self.is_old() {
            return -(-self.float()).ln_1p();
        }
        loop {
            let r = self.u64() >> 3;
            let i = (r & 0xff) as usize;
            let r = r >> 8;
            let x = r as f64 * f64::from_bits(WE[i]);
            if r < KE[i] { return x; }
            if i == 0 { return 7.697_117_470_131_05 - (-self.float()).ln_1p(); }
            let (f, g) = (f64::from_bits(FE[i - 1]), f64::from_bits(FE[i]));
            if (f - g) * self.float() + g < (-x).exp() { return x; }
        }
    }
    /// The numbers from 0 to `n` in another order.
    pub fn order(&mut self, n: usize) -> Vec<i64> {
        let mut out: Vec<i64> = (0..n as i64).collect();
        for i in (1..n).rev() {
            let j = self.masked(i as u64) as usize;
            out.swap(i, j);
        }
        out
    }
    /// `k` different numbers below `n`.
    pub fn some(&mut self, n: usize, k: usize, shuffled: bool) -> Vec<i64> {
        if self.is_old() {
            let mut all = self.order(n);
            all.truncate(k);
            return all;
        }
        let limit = if shuffled { 50 } else { 20 };
        if n > 10000 && k > n / limit {
            // Shuffles only the end of all numbers.
            let mut all: Vec<i64> = (0..n as i64).collect();
            let first = (n - k).max(1);
            for i in (first..n).rev() {
                let j = self.whole(i as u64) as usize;
                all.swap(i, j);
            }
            return all[n - k..].to_vec();
        }
        // Floyd's method.
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::with_capacity(k);
        for j in n - k..n {
            let x = self.whole(j as u64) as i64;
            let x = if seen.insert(x) { x } else { seen.insert(j as i64); j as i64 };
            out.push(x);
        }
        if shuffled {
            for i in (1..k).rev() {
                let j = self.whole(i as u64) as usize;
                out.swap(i, j);
            }
        }
        out
    }
    pub fn gamma(&mut self, shape: f64) -> f64 {
        if shape == 1.0 { return self.exponential(); }
        if shape == 0.0 { return 0.0; }
        if shape < 1.0 {
            loop {
                let (u, v) = (self.float(), self.exponential());
                if u <= 1.0 - shape {
                    let x = u.powf(1.0 / shape);
                    if x <= v { return x; }
                } else {
                    let y = -((1.0 - u) / shape).ln();
                    let x = (1.0 - shape + shape * y).powf(1.0 / shape);
                    if x <= v + y { return x; }
                }
            }
        }
        let b = shape - 1.0 / 3.0;
        let c = 1.0 / (9.0 * b).sqrt();
        loop {
            let (mut x, mut v);
            loop {
                x = self.normal();
                v = 1.0 + c * x;
                if v > 0.0 { break; }
            }
            v = v * v * v;
            let u = self.float();
            if u < 1.0 - 0.0331 * (x * x) * (x * x) || u.ln() < 0.5 * x * x + b * (1.0 - v + v.ln()) { return b * v; }
        }
    }
    pub fn beta(&mut self, a: f64, b: f64) -> f64 {
        if a > 1.0 || b > 1.0 {
            let (x, y) = (self.gamma(a), self.gamma(b));
            return x / (x + y);
        }
        loop {
            let (u, v) = (self.float(), self.float());
            let (x, y) = (u.powf(1.0 / a), v.powf(1.0 / b));
            if x + y <= 1.0 && u + v > 0.0 {
                if x + y > 0.0 { return x / (x + y); }
                let (x, y) = (u.ln() / a, v.ln() / b);
                let most = x.max(y);
                return (x - most - ((x - most).exp() + (y - most).exp()).ln()).exp();
            }
        }
    }
    pub fn laplace(&mut self, loc: f64, scale: f64) -> f64 {
        loop {
            let u = self.float();
            if u >= 0.5 { return loc - scale * (2.0 - u - u).ln(); }
            if u > 0.0 { return loc + scale * (u + u).ln(); }
        }
    }
    pub fn poisson(&mut self, lam: f64) -> i64 {
        if lam == 0.0 { return 0; }
        if lam < 10.0 {
            let (limit, mut n, mut product) = ((-lam).exp(), 0, 1.0);
            loop {
                product *= self.float();
                if product <= limit { return n; }
                n += 1;
            }
        }
        let b = 0.931 + 2.53 * lam.sqrt();
        let a = -0.059 + 0.02483 * b;
        let (inv, vr) = (1.1239 + 1.1328 / (b - 3.4), 0.9277 - 3.6224 / (b - 2.0));
        loop {
            let (u, v) = (self.float() - 0.5, self.float());
            let us = 0.5 - u.abs();
            let k = ((2.0 * a / us + b) * u + lam + 0.43).floor();
            if us >= 0.07 && v <= vr { return k as i64; }
            if k < 0.0 || us < 0.013 && v > us { continue; }
            if v.ln() + inv.ln() - (a / (us * us) + b).ln() <= -lam + k * lam.ln() - log_gamma(k + 1.0) { return k as i64; }
        }
    }
    /// How often something with the chance `p` happens in `n` tries.
    pub fn binomial(&mut self, n: i64, p: f64) -> i64 {
        if n == 0 || p == 0.0 { return 0; }
        let small = if p <= 0.5 { p } else { 1.0 - p };
        let x = if small * n as f64 <= 30.0 { self.binomial_few(n, small) } else { self.binomial_many(n, small) };
        if p <= 0.5 { x } else { n - x }
    }
    fn binomial_few(&mut self, n: i64, p: f64) -> i64 {
        let q = 1.0 - p;
        let none = (n as f64 * (-p).ln_1p()).exp();
        let np = n as f64 * p;
        let bound = (n as f64).min(np + 10.0 * (np * q + 1.0).sqrt()) as i64;
        let (mut x, mut px, mut u) = (0, none, self.float());
        while u > px {
            x += 1;
            if x > bound {
                (x, px, u) = (0, none, self.float());
            } else {
                u -= px;
                px = ((n - x + 1) as f64 * p * px) / (x as f64 * q);
            }
        }
        x
    }
    /// The method BTPE of Kachitvichyanukul and Schmeiser.
    fn binomial_many(&mut self, count: i64, r: f64) -> i64 {
        let n = count as f64;
        let q = 1.0 - r;
        let fm = n * r + r;
        let m = fm.floor();
        let p1 = (2.195 * (n * r * q).sqrt() - 4.6 * q).floor() + 0.5;
        let xm = m + 0.5;
        let (xl, xr) = (xm - p1, xm + p1);
        let c = 0.134 + 20.5 / (15.3 + m);
        let a = (fm - xl) / (fm - xl * r);
        let left = a * (1.0 + a / 2.0);
        let a = (xr - fm) / (xr * q);
        let right = a * (1.0 + a / 2.0);
        let p2 = p1 * (1.0 + 2.0 * c);
        let p3 = p2 + c / left;
        let p4 = p3 + c / right;
        let nrq = n * r * q;
        loop {
            let u = self.float() * p4;
            let mut v = self.float();
            let y;
            if u <= p1 {
                return (xm - p1 * v + u).floor() as i64;
            } else if u <= p2 {
                let x = xl + (u - p1) / c;
                v = v * c + 1.0 - (m - x + 0.5).abs() / p1;
                if v > 1.0 { continue; }
                y = x.floor();
            } else if u <= p3 {
                y = (xl + v.ln() / left).floor();
                if y < 0.0 || v == 0.0 { continue; }
                v = v * (u - p2) * left;
            } else {
                y = (xr - v.ln() / right).floor();
                if y > n || v == 0.0 { continue; }
                v = v * (u - p3) * right;
            }
            let k = (y - m).abs();
            if !(k > 20.0 && k < nrq / 2.0 - 1.0) {
                let s = r / q;
                let a = s * (n + 1.0);
                let mut f = 1.0;
                for i in m as i64 + 1..=y as i64 { f *= a / i as f64 - s; }
                for i in y as i64 + 1..=m as i64 { f /= a / i as f64 - s; }
                if v <= f { return y as i64; }
                continue;
            }
            let rho = (k / nrq) * ((k * (k / 3.0 + 0.625) + 0.166_666_666_666_666_66) / nrq + 0.5);
            let t = -k * k / (2.0 * nrq);
            let a = v.ln();
            if a < t - rho { return y as i64; }
            if a > t + rho { continue; }
            let (x1, f1, z, w) = (y + 1.0, m + 1.0, n + 1.0 - m, n - y + 1.0);
            let rest = |x: f64| { let s = x * x; (13680.0 - (462.0 - (132.0 - (99.0 - 140.0 / s) / s) / s) / s) / x / 166320.0 };
            let most = xm * (f1 / x1).ln() + (n - m + 0.5) * (z / w).ln() + (y - m) * (w * r / (x1 * q)).ln() + rest(f1) + rest(z) + rest(x1) + rest(w);
            if a <= most { return y as i64; }
        }
    }
}

/// The logarithm of the gamma function, for x of 1 or more.
fn log_gamma(x: f64) -> f64 {
    const A: [f64; 10] = [
        8.333333333333333e-02, -2.777777777777778e-03, 7.936507936507937e-04, -5.952380952380952e-04, 8.417508417508418e-04,
        -1.917526917526918e-03, 6.410256410256410e-03, -2.955065359477124e-02, 1.796443723688307e-01, -1.39243221690590e+00,
    ];
    if x == 1.0 || x == 2.0 { return 0.0; }
    let n = if x < 7.0 { (7.0 - x) as i64 } else { 0 };
    let mut x0 = x + n as f64;
    let x2 = (1.0 / x0) * (1.0 / x0);
    let sum = A.iter().rev().skip(1).fold(A[9], |sum, a| sum * x2 + a);
    let mut out = sum / x0 + 0.5 * 1.837_877_066_409_345_3 + (x0 - 0.5) * x0.ln() - x0;
    for _ in 0..n {
        out -= (x0 - 1.0).ln();
        x0 -= 1.0;
    }
    out
}
