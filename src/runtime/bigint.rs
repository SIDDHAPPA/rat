
/// An `int` of any size, for programs built with `--big-ints`. `Big` only has numbers that
/// don't fit in 64 bits, so equal numbers always look the same.
enum RatInt {
    Small(i64),
    Big(RatBigRef),
}

/// Copies of a large number share it.
struct RatBigRef(std::mem::ManuallyDrop<std::sync::Arc<RatBig>>);

impl RatBigRef {
    fn new(big: RatBig) -> RatBigRef {
        RatBigRef(std::mem::ManuallyDrop::new(std::sync::Arc::new(big)))
    }
}

impl Drop for RatBigRef {
    #[inline(always)]
    fn drop(&mut self) {
        // SAFETY: nothing uses the value after `drop`.
        rat_big_free(unsafe { std::mem::ManuallyDrop::take(&mut self.0) });
    }
}

#[cold]
#[inline(never)]
fn rat_big_free(big: std::sync::Arc<RatBig>) {
    drop(big);
}

impl std::ops::Deref for RatBigRef {
    type Target = RatBig;
    #[inline(always)]
    fn deref(&self) -> &RatBig {
        &self.0
    }
}

/// What a `RatInt` holds, for the functions that large numbers need. If they took a `&RatInt`,
/// the computer would keep small numbers in memory too, which is much slower than in registers.
#[derive(Clone, Copy)]
enum RatIntView {
    Small(i64),
    Big(*const RatBig),
}

impl RatIntView {
    /// The number, while the one that this is a view of still exists.
    #[inline]
    fn number(self) -> std::mem::ManuallyDrop<RatInt> {
        std::mem::ManuallyDrop::new(match self {
            RatIntView::Small(n) => RatSmall(n),
            // SAFETY: the pointer is from an `Arc`, and `ManuallyDrop` leaves its count as it is.
            RatIntView::Big(p) => RatInt::Big(RatBigRef(std::mem::ManuallyDrop::new(unsafe { std::sync::Arc::from_raw(p) }))),
        })
    }
}

/// Calls `f` for two numbers that aren't both small.
#[cold]
#[inline(never)]
fn rat_big_slow<R>(a: RatIntView, b: RatIntView, f: fn(&RatInt, &RatInt) -> R) -> R {
    f(&a.number(), &b.number())
}

#[cold]
#[inline(never)]
fn rat_big_copy(a: RatIntView) -> RatInt {
    match &*a.number() {
        RatSmall(n) => RatSmall(*n),
        RatInt::Big(b) => RatInt::Big(RatBigRef(b.0.clone())),
    }
}

impl Clone for RatInt {
    #[inline(always)]
    fn clone(&self) -> RatInt {
        if let RatSmall(n) = self { RatSmall(*n) } else { rat_big_copy(self.view()) }
    }
}

impl PartialEq for RatInt {
    #[inline(always)]
    fn eq(&self, other: &RatInt) -> bool {
        if let (RatSmall(a), RatSmall(b)) = (self, other) {
            return a == b;
        }
        rat_big_slow(self.view(), other.view(), |a, b| match (a, b) {
            (RatInt::Big(a), RatInt::Big(b)) => **a == **b,
            _ => false,
        })
    }
}

impl Eq for RatInt {}

/// The size of the number is `parts[0] + parts[1] * 2**64 + ...`, and the last part isn't 0.
#[derive(Clone, PartialEq, Eq, Hash)]
struct RatBig {
    negative: bool,
    parts: Vec<u64>,
}

use RatInt::Small as RatSmall;

impl RatInt {
    #[inline(always)]
    fn view(&self) -> RatIntView {
        match self {
            RatSmall(n) => RatIntView::Small(*n),
            RatInt::Big(b) => RatIntView::Big(std::sync::Arc::as_ptr(&b.0)),
        }
    }

    fn of(negative: bool, mut parts: Vec<u64>) -> RatInt {
        while parts.last() == Some(&0) {
            parts.pop();
        }
        match parts[..] {
            [] => RatSmall(0),
            [n] if n <= i64::MAX as u64 => RatSmall(if negative { -(n as i64) } else { n as i64 }),
            [n] if negative && n == 1 << 63 => RatSmall(i64::MIN),
            _ => RatInt::Big(RatBigRef::new(RatBig { negative, parts })),
        }
    }

    fn of_i128(n: i128) -> RatInt {
        let size = n.unsigned_abs();
        RatInt::of(n < 0, vec![size as u64, (size >> 64) as u64])
    }

    /// Is it negative, and its size. `space` holds the size of a small number.
    #[inline]
    fn parts<'a>(&'a self, space: &'a mut [u64; 1]) -> (bool, &'a [u64]) {
        match self {
            RatSmall(n) => {
                space[0] = n.unsigned_abs();
                (*n < 0, if *n == 0 { &[] } else { &space[..] })
            }
            RatInt::Big(b) => (b.negative, &b.parts),
        }
    }

    fn is_negative(&self) -> bool {
        match self {
            RatSmall(n) => *n < 0,
            RatInt::Big(b) => b.negative,
        }
    }

    fn is_zero(&self) -> bool {
        matches!(self, RatSmall(0))
    }

    fn is_odd(&self) -> bool {
        match self {
            RatSmall(n) => n & 1 == 1,
            RatInt::Big(b) => b.parts[0] & 1 == 1,
        }
    }

    fn abs(self) -> RatInt {
        if self.is_negative() { -self } else { self }
    }

    /// The nearest number that fits in 64 bits, for places in a list or a text.
    fn nearest(&self) -> i64 {
        match self {
            RatSmall(n) => *n,
            RatInt::Big(b) => if b.negative { i64::MIN } else { i64::MAX },
        }
    }

    fn small_or(&self) -> Result<i64, RatPayload> {
        match self {
            RatSmall(n) => Ok(*n),
            _ => Err(rat_payload("OverflowError", "this int is too large here: it must fit in 64 bits".to_string())),
        }
    }

    /// The lowest 64 bits.
    fn wrapped(&self) -> i64 {
        match self {
            RatSmall(n) => *n,
            RatInt::Big(b) => if b.negative { (b.parts[0] as i64).wrapping_neg() } else { b.parts[0] as i64 },
        }
    }

    fn bits(&self) -> usize {
        let mut space = [0];
        rat_big_bits(self.parts(&mut space).1)
    }

    fn float_or(&self) -> Result<f64, RatPayload> {
        let RatInt::Big(b) = self else { return Ok(self.nearest() as f64) };
        let x = rat_big_float(&b.parts, 0, false);
        if x.is_infinite() {
            return Err(rat_payload("OverflowError", "int too large to convert to float".to_string()));
        }
        Ok(if b.negative { -x } else { x })
    }

    /// The text of its size with `radix` 2, 8, 10 or 16.
    fn digits(&self, radix: u32) -> String {
        let mut space = [0];
        let (_, parts) = self.parts(&mut space);
        // As many digits at once as fit in 64 bits.
        let (size, count) = match radix {
            2 => (1 << 63, 63),
            8 => (1 << 63, 21),
            16 => (1 << 60, 15),
            _ => (10_000_000_000_000_000_000, 19),
        };
        // Large numbers are cut in halves, which is much faster: here is `size` to the power of
        // 16, 32, 64, ...
        let mut powers: Vec<Vec<u64>> = Vec::new();
        while parts.len() > powers.last().map_or(32, |p| 2 * p.len() - 2) {
            let mut power = match powers.last() {
                Some(p) => rat_big_times(p, p),
                None => {
                    let mut p = vec![1];
                    (0..16).for_each(|_| rat_big_mul_add(&mut p, size, 0));
                    p
                }
            };
            rat_big_trim(&mut power);
            powers.push(power);
        }
        let mut groups = Vec::new();
        rat_big_groups(parts, size, &powers, &mut groups);
        let mut groups = groups.into_iter().rev().skip_while(|n| *n == 0);
        let first = groups.next().unwrap_or(0);
        let mut out = match radix {
            2 => format!("{:b}", first),
            8 => format!("{:o}", first),
            16 => format!("{:x}", first),
            _ => first.to_string(),
        };
        for n in groups {
            out.push_str(&match radix {
                2 => format!("{:0>1$b}", n, count),
                8 => format!("{:0>1$o}", n, count),
                16 => format!("{:0>1$x}", n, count),
                _ => format!("{:0>1$}", n, count),
            });
        }
        out
    }

    /// A number whose `digits` were checked already.
    fn read(negative: bool, digits: &str, radix: u32) -> RatInt {
        let mut parts: Vec<u64> = Vec::new();
        for group in digits.as_bytes().chunks(12) {
            let mut n = 0;
            for c in group {
                n = n * radix as u64 + (*c as char).to_digit(radix).unwrap_or(0) as u64;
            }
            rat_big_mul_add(&mut parts, (radix as u64).pow(group.len() as u32), n);
        }
        RatInt::of(negative, parts)
    }

    /// At least `len` parts of the number as the computer stores negative numbers.
    fn twos(&self, len: usize) -> Vec<u64> {
        let mut space = [0];
        let (negative, parts) = self.parts(&mut space);
        let mut out = parts.to_vec();
        out.resize(len, 0);
        if negative {
            rat_big_negate(&mut out);
        }
        out
    }

    fn of_twos(mut parts: Vec<u64>) -> RatInt {
        let negative = parts.last().is_some_and(|n| n >> 63 == 1);
        if negative {
            rat_big_negate(&mut parts);
        }
        RatInt::of(negative, parts)
    }

    fn bitwise(&self, other: &RatInt, f: impl Fn(u64, u64) -> u64) -> RatInt {
        let len = self.bits().max(other.bits()) / 64 + 2;
        RatInt::of_twos(self.twos(len).into_iter().zip(other.twos(len)).map(|(a, b)| f(a, b)).collect())
    }

    fn big_add(&self, other: &RatInt, minus: bool) -> RatInt {
        let (mut a, mut b) = ([0], [0]);
        let ((an, a), (bn, b)) = (self.parts(&mut a), other.parts(&mut b));
        let bn = bn != minus;
        if an == bn {
            return RatInt::of(an, rat_big_sum(a, b));
        }
        match rat_big_order(a, b) {
            std::cmp::Ordering::Less => RatInt::of(bn, rat_big_less(b, a)),
            _ => RatInt::of(an, rat_big_less(a, b)),
        }
    }

    fn big_mul(&self, other: &RatInt) -> RatInt {
        if let (RatSmall(a), RatSmall(b)) = (self, other) {
            return RatInt::of_i128(*a as i128 * *b as i128);
        }
        let (mut a, mut b) = ([0], [0]);
        let ((an, a), (bn, b)) = (self.parts(&mut a), other.parts(&mut b));
        RatInt::of(an != bn, rat_big_times(a, b))
    }

    /// `self // other` and `self % other`, where `other` isn't 0.
    fn big_divmod(&self, other: &RatInt) -> (RatInt, RatInt) {
        if let (RatSmall(a), RatSmall(b)) = (self, other) {
            let (a, b) = (*a as i128, *b as i128);
            let (q, r) = (a / b, a % b);
            let (q, r) = if r != 0 && (r < 0) != (b < 0) { (q - 1, r + b) } else { (q, r) };
            return (RatInt::of_i128(q), RatInt::of_i128(r));
        }
        let (mut a, mut b) = ([0], [0]);
        let ((an, a), (bn, b)) = (self.parts(&mut a), other.parts(&mut b));
        let (q, r) = rat_big_divide(a, b);
        let (q, r) = (RatInt::of(an != bn, q), RatInt::of(an, r));
        if !r.is_zero() && an != bn { (&q - &RatSmall(1), &r + other) } else { (q, r) }
    }

    fn shifted_left(&self, count: usize) -> RatInt {
        let mut space = [0];
        let (negative, parts) = self.parts(&mut space);
        RatInt::of(negative, rat_big_shl(parts, count))
    }

    /// `self ** exp`, where `exp` isn't negative.
    fn power(&self, exp: u64) -> RatInt {
        let (mut base, mut left, mut out) = (self.clone(), exp, RatSmall(1));
        while left > 0 {
            if left & 1 == 1 {
                out = &out * &base;
            }
            left >>= 1;
            if left > 0 {
                base = &base * &base;
            }
        }
        out
    }
}

fn rat_big_bits(parts: &[u64]) -> usize {
    parts.last().map_or(0, |n| parts.len() * 64 - n.leading_zeros() as usize)
}

fn rat_big_order(a: &[u64], b: &[u64]) -> std::cmp::Ordering {
    a.len().cmp(&b.len()).then_with(|| a.iter().rev().cmp(b.iter().rev()))
}

fn rat_big_negate(parts: &mut [u64]) {
    let mut carry = true;
    for p in parts {
        (*p, carry) = (!*p).overflowing_add(carry as u64);
    }
}

fn rat_big_trim(parts: &mut Vec<u64>) {
    while parts.last() == Some(&0) {
        parts.pop();
    }
}

/// `to += from * 2**(64 * at)`, where `to` has space for it.
fn rat_big_add_at(to: &mut [u64], from: &[u64], at: usize) {
    let mut carry = false;
    let mut from = from.iter();
    for t in &mut to[at..] {
        let f = from.next();
        if f.is_none() && !carry {
            return;
        }
        let (n, over) = t.overflowing_add(f.copied().unwrap_or(0));
        let (n, more) = n.overflowing_add(carry as u64);
        (*t, carry) = (n, over || more);
    }
}

fn rat_big_sum(a: &[u64], b: &[u64]) -> Vec<u64> {
    let (long, short) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    let mut out = Vec::with_capacity(long.len() + 1);
    out.extend_from_slice(long);
    out.push(0);
    rat_big_add_at(&mut out, short, 0);
    out
}

/// `a - b`, where `a` isn't smaller.
fn rat_big_less(a: &[u64], b: &[u64]) -> Vec<u64> {
    let mut out = a.to_vec();
    let mut borrow = false;
    let mut b = b.iter();
    for o in &mut out {
        let f = b.next();
        if f.is_none() && !borrow {
            break;
        }
        let (n, under) = o.overflowing_sub(f.copied().unwrap_or(0));
        let (n, more) = n.overflowing_sub(borrow as u64);
        (*o, borrow) = (n, under || more);
    }
    rat_big_trim(&mut out);
    out
}

fn rat_big_mul_add(parts: &mut Vec<u64>, by: u64, plus: u64) {
    let mut carry = plus as u128;
    for p in parts.iter_mut() {
        let n = *p as u128 * by as u128 + carry;
        *p = n as u64;
        carry = n >> 64;
    }
    if carry > 0 {
        parts.push(carry as u64);
    }
}

fn rat_big_times(a: &[u64], b: &[u64]) -> Vec<u64> {
    let (a, b) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    let mut out = vec![0; a.len() + b.len()];
    if b.len() < 40 {
        for (i, x) in b.iter().enumerate() {
            let mut carry = 0u128;
            for (o, y) in out[i..].iter_mut().zip(a) {
                let n = *x as u128 * *y as u128 + *o as u128 + carry;
                *o = n as u64;
                carry = n >> 64;
            }
            out[i + a.len()] = carry as u64;
        }
    } else if a.len() >= 2 * b.len() {
        for (i, a) in a.chunks(b.len()).enumerate() {
            rat_big_add_at(&mut out, &rat_big_times(a, b), i * b.len());
        }
    } else {
        // Three multiplications of half the length instead of four.
        let half = a.len().div_ceil(2);
        let ((a0, a1), (b0, b1)) = (a.split_at(half), b.split_at(half));
        let low = rat_big_times(a0, b0);
        let high = rat_big_times(a1, b1);
        let both = rat_big_times(&rat_big_sum(a0, a1), &rat_big_sum(b0, b1));
        let middle = rat_big_less(&rat_big_less(&both, &low), &high);
        rat_big_add_at(&mut out, &low, 0);
        rat_big_add_at(&mut out, &high, 2 * half);
        rat_big_add_at(&mut out, &middle, half);
    }
    out
}

/// Adds the digits of `parts` in the number system of `size` to `out`, the last one first.
/// `powers` are `size` to the power of 16, 32, 64, ...
fn rat_big_groups(parts: &[u64], size: u64, powers: &[Vec<u64>], out: &mut Vec<u64>) {
    let Some((power, smaller)) = powers.split_last() else {
        let mut left = parts.to_vec();
        while !left.is_empty() {
            out.push(rat_big_div_small(&mut left, size));
        }
        return;
    };
    let end = out.len() + (8 << powers.len());
    let (mut high, low) = rat_big_divide(parts, power);
    rat_big_trim(&mut high);
    rat_big_groups(&low, size, smaller, out);
    out.resize(end, 0);
    rat_big_groups(&high, size, smaller, out);
}

/// Divides `parts` and returns what is left.
fn rat_big_div_small(parts: &mut Vec<u64>, by: u64) -> u64 {
    let mut rest = 0u64;
    for p in parts.iter_mut().rev() {
        let n = (rest as u128) << 64 | *p as u128;
        *p = (n / by as u128) as u64;
        rest = (n % by as u128) as u64;
    }
    rat_big_trim(parts);
    rest
}

fn rat_big_shl(parts: &[u64], count: usize) -> Vec<u64> {
    if parts.is_empty() {
        return Vec::new();
    }
    let bits = count % 64;
    let mut out = vec![0; count / 64];
    let mut carry = 0;
    for p in parts {
        out.push(p << bits | carry);
        carry = if bits == 0 { 0 } else { p >> (64 - bits) };
    }
    out.push(carry);
    rat_big_trim(&mut out);
    out
}

/// The parts without the lowest `count` bits.
fn rat_big_shr(parts: &[u64], count: usize) -> Vec<u64> {
    let bits = count % 64;
    let parts = &parts[parts.len().min(count / 64)..];
    let part = |i: usize| {
        let high = parts.get(i + 1).copied().unwrap_or(0);
        if bits == 0 { parts[i] } else { parts[i] >> bits | high << (64 - bits) }
    };
    let mut out: Vec<u64> = (0..parts.len()).map(part).collect();
    rat_big_trim(&mut out);
    out
}

/// Long division (Knuth, volume 2, algorithm D).
fn rat_big_divide(a: &[u64], b: &[u64]) -> (Vec<u64>, Vec<u64>) {
    if rat_big_order(a, b).is_lt() {
        return (Vec::new(), a.to_vec());
    }
    if let [by] = b {
        let mut q = a.to_vec();
        let rest = rat_big_div_small(&mut q, *by);
        return (q, vec![rest]);
    }
    let shift = b[b.len() - 1].leading_zeros() as usize;
    let b = rat_big_shl(b, shift);
    let mut a = rat_big_shl(a, shift);
    let n = b.len();
    a.push(0);
    if a.len() < n + 1 {
        a.push(0);
    }
    let (first, second) = (b[n - 1] as u128, b[n - 2] as u128);
    let mut q = vec![0; a.len() - n];
    for j in (0..a.len() - n).rev() {
        let top = (a[j + n] as u128) << 64 | a[j + n - 1] as u128;
        let (mut guess, mut rest) = (top / first, top % first);
        while guess >> 64 != 0 || guess * second > (rest << 64 | a[j + n - 2] as u128) {
            guess -= 1;
            rest += first;
            if rest >> 64 != 0 {
                break;
            }
        }
        let (mut carry, mut borrow) = (0u128, false);
        for i in 0..n {
            let product = guess * b[i] as u128 + carry;
            carry = product >> 64;
            let (x, under) = a[i + j].overflowing_sub(product as u64);
            let (x, more) = x.overflowing_sub(borrow as u64);
            (a[i + j], borrow) = (x, under || more);
        }
        let (x, under) = a[j + n].overflowing_sub(carry as u64);
        let (x, more) = x.overflowing_sub(borrow as u64);
        a[j + n] = x;
        if under || more {
            guess -= 1;
            let mut carry = 0u128;
            for i in 0..n {
                let sum = a[i + j] as u128 + b[i] as u128 + carry;
                a[i + j] = sum as u64;
                carry = sum >> 64;
            }
            a[j + n] = a[j + n].wrapping_add(carry as u64);
        }
        q[j] = guess as u64;
    }
    rat_big_trim(&mut a);
    (q, rat_big_shr(&a, shift))
}

/// The float nearest to `parts * 2**exp`. `more` says that the number is a bit larger.
fn rat_big_float(parts: &[u64], exp: i64, more: bool) -> f64 {
    let bits = rat_big_bits(parts);
    if bits == 0 {
        return 0.0;
    }
    let drop = bits.saturating_sub(64);
    let mut top = rat_big_shr(parts, drop)[0];
    // The last bit only matters for rounding, and says whether something was dropped.
    let lost = more || parts.iter().take(drop / 64).any(|p| *p != 0)
        || drop % 64 != 0 && parts[drop / 64] << (64 - drop % 64) != 0;
    if lost {
        let zeros = top.leading_zeros();
        top = top << zeros | 1;
        return rat_big_scale(top as f64, exp + drop as i64 - zeros as i64);
    }
    rat_big_scale(top as f64, exp + drop as i64)
}

/// `x * 2**exp`
fn rat_big_scale(mut x: f64, exp: i64) -> f64 {
    let mut left = exp.clamp(-3000, 3000) as i32;
    while left != 0 {
        let step = left.clamp(-900, 900);
        x *= 2f64.powi(step);
        left -= step;
    }
    x
}

macro_rules! rat_int_op {
    ($trait:ident, $fn:ident, $assign:ident, $assign_fn:ident, $small:expr, $big:expr) => {
        impl std::ops::$trait<&RatInt> for &RatInt {
            type Output = RatInt;
            #[inline(always)]
            fn $fn(self, other: &RatInt) -> RatInt {
                if let (RatSmall(a), RatSmall(b)) = (self, other) {
                    let small: fn(i64, i64) -> Option<i64> = $small;
                    if let Some(n) = small(*a, *b) {
                        return RatSmall(n);
                    }
                }
                rat_big_slow(self.view(), other.view(), $big)
            }
        }
        impl std::ops::$trait<RatInt> for &RatInt {
            type Output = RatInt;
            #[inline(always)]
            fn $fn(self, other: RatInt) -> RatInt {
                std::ops::$trait::$fn(self, &other)
            }
        }
        impl std::ops::$trait<&RatInt> for RatInt {
            type Output = RatInt;
            #[inline(always)]
            fn $fn(self, other: &RatInt) -> RatInt {
                std::ops::$trait::$fn(&self, other)
            }
        }
        impl std::ops::$trait<RatInt> for RatInt {
            type Output = RatInt;
            #[inline(always)]
            fn $fn(self, other: RatInt) -> RatInt {
                std::ops::$trait::$fn(&self, &other)
            }
        }
        impl std::ops::$assign<RatInt> for RatInt {
            #[inline(always)]
            fn $assign_fn(&mut self, other: RatInt) {
                *self = std::ops::$trait::$fn(&*self, &other);
            }
        }
    };
}

rat_int_op!(Add, add, AddAssign, add_assign, |a, b| a.checked_add(b), |a, b| a.big_add(b, false));
rat_int_op!(Sub, sub, SubAssign, sub_assign, |a, b| a.checked_sub(b), |a, b| a.big_add(b, true));
rat_int_op!(Mul, mul, MulAssign, mul_assign, |a, b| a.checked_mul(b), |a, b| a.big_mul(b));
rat_int_op!(BitAnd, bitand, BitAndAssign, bitand_assign, |a, b| Some(a & b), |a, b| a.bitwise(b, |x, y| x & y));
rat_int_op!(BitOr, bitor, BitOrAssign, bitor_assign, |a, b| Some(a | b), |a, b| a.bitwise(b, |x, y| x | y));
rat_int_op!(BitXor, bitxor, BitXorAssign, bitxor_assign, |a, b| Some(a ^ b), |a, b| a.bitwise(b, |x, y| x ^ y));

impl std::ops::Neg for RatInt {
    type Output = RatInt;
    #[inline]
    fn neg(self) -> RatInt {
        match &self {
            RatSmall(n) if *n != i64::MIN => RatSmall(-n),
            _ => rat_big_slow(RatIntView::Small(0), self.view(), |a, b| a.big_add(b, true)),
        }
    }
}

impl std::ops::Not for RatInt {
    type Output = RatInt;
    #[inline]
    fn not(self) -> RatInt {
        match &self {
            RatSmall(n) => RatSmall(!n),
            _ => rat_big_slow(RatIntView::Small(-1), self.view(), |a, b| a.big_add(b, true)),
        }
    }
}

impl Ord for RatInt {
    #[inline(always)]
    fn cmp(&self, other: &RatInt) -> std::cmp::Ordering {
        if let (RatSmall(a), RatSmall(b)) = (self, other) {
            return a.cmp(b);
        }
        rat_big_slow(self.view(), other.view(), |a, b| {
            let (mut x, mut y) = ([0], [0]);
            let ((an, a), (bn, b)) = (a.parts(&mut x), b.parts(&mut y));
            match (an, bn) {
                (false, false) => rat_big_order(a, b),
                (true, true) => rat_big_order(b, a),
                _ => bn.cmp(&an),
            }
        })
    }
}

impl PartialOrd for RatInt {
    #[inline(always)]
    fn partial_cmp(&self, other: &RatInt) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
    #[inline(always)]
    fn lt(&self, other: &RatInt) -> bool {
        if let (RatSmall(a), RatSmall(b)) = (self, other) { a < b } else { self.cmp(other).is_lt() }
    }
    #[inline(always)]
    fn le(&self, other: &RatInt) -> bool {
        if let (RatSmall(a), RatSmall(b)) = (self, other) { a <= b } else { self.cmp(other).is_le() }
    }
    #[inline(always)]
    fn gt(&self, other: &RatInt) -> bool {
        other.lt(self)
    }
    #[inline(always)]
    fn ge(&self, other: &RatInt) -> bool {
        other.le(self)
    }
}

impl std::hash::Hash for RatInt {
    #[inline]
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        match self {
            RatSmall(n) => h.write_i64(*n),
            RatInt::Big(b) => (**b).hash(h),
        }
    }
}

impl Default for RatInt {
    #[inline(always)]
    fn default() -> RatInt {
        RatSmall(0)
    }
}

impl PartialEq<i64> for RatInt {
    #[inline(always)]
    fn eq(&self, other: &i64) -> bool {
        matches!(self, RatSmall(n) if n == other)
    }
}

impl std::str::FromStr for RatInt {
    type Err = ();
    fn from_str(s: &str) -> Result<RatInt, ()> {
        big_rat_parse_int_or(s).map_err(|_| ())
    }
}

/// `start, start + 1, ...`
fn rat_int_from(start: RatInt) -> impl Iterator<Item = RatInt> {
    (0i64..).map(move |i| &start + &RatSmall(i))
}

impl From<bool> for RatInt {
    fn from(b: bool) -> RatInt {
        RatSmall(b as i64)
    }
}

impl std::fmt::Display for RatInt {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            RatSmall(n) => n.fmt(f),
            _ => write!(f, "{}{}", if self.is_negative() { "-" } else { "" }, self.digits(10)),
        }
    }
}

impl std::fmt::Debug for RatInt {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        std::fmt::Display::fmt(self, f)
    }
}

impl RatShow for RatInt {
    fn rat_repr(&self) -> String {
        self.to_string()
    }
}

impl RatCompareNumber<f64> for RatInt {
    #[inline(always)]
    fn rat_compare(self, other: f64) -> Option<std::cmp::Ordering> {
        match self {
            RatSmall(n) => n.rat_compare(other),
            _ if other.is_nan() => None,
            _ if other.is_infinite() => 0.0.partial_cmp(&other),
            _ => Some(self.cmp(&rat_big_of_float(other))),
        }
    }
}

impl RatCompareNumber<RatInt> for f64 {
    #[inline(always)]
    fn rat_compare(self, other: RatInt) -> Option<std::cmp::Ordering> {
        other.rat_compare(self).map(|o| o.reverse())
    }
}

/// What `as` does for the numbers of Rust.
trait RatAs {
    fn rat_as_int(&self) -> RatInt;
    fn rat_as_f64(&self) -> f64;
    fn rat_as_usize(&self) -> usize;
}

macro_rules! rat_as {
    ($($ty:ty),*) => {$(
        impl RatAs for $ty {
            #[inline(always)]
            fn rat_as_int(&self) -> RatInt { RatSmall(*self as i64) }
            #[inline(always)]
            fn rat_as_f64(&self) -> f64 { *self as i64 as f64 }
            #[inline(always)]
            fn rat_as_usize(&self) -> usize { *self as usize }
        }
    )*};
}

rat_as!(bool, u8, usize, i64);

impl RatAs for f64 {
    fn rat_as_int(&self) -> RatInt { rat_big_float_to_int(*self) }
    #[inline(always)]
    fn rat_as_f64(&self) -> f64 { *self }
    fn rat_as_usize(&self) -> usize { *self as usize }
}

impl RatAs for RatInt {
    #[inline(always)]
    fn rat_as_int(&self) -> RatInt { self.clone() }
    #[inline(always)]
    fn rat_as_f64(&self) -> f64 {
        if let RatSmall(n) = self { *n as f64 } else { rat_big_slow(self.view(), RatIntView::Small(0), |a, _| rat_ok(a.float_or())) }
    }
    #[inline(always)]
    fn rat_as_usize(&self) -> usize { self.nearest() as usize }
}

/// Like `RatRange`, for numbers of any size.
#[derive(Clone)]
enum RatIntRange {
    Small(RatRange),
    Big(RatInt, RatInt, RatInt),
}

impl Default for RatIntRange {
    fn default() -> Self {
        RatIntRange::Small(Default::default())
    }
}

impl RatIntRange {
    #[inline]
    fn new(start: RatInt, stop: RatInt, step: RatInt) -> Self {
        rat_ok(Self::new_or(start, stop, step))
    }

    #[inline]
    fn new_or(start: RatInt, stop: RatInt, step: RatInt) -> Result<Self, RatPayload> {
        if let (RatSmall(a), RatSmall(b), RatSmall(c)) = (&start, &stop, &step) {
            // The number after the last one must fit too.
            if b.checked_add(*c).is_some() {
                return rat_range_or(*a, *b, *c).map(RatIntRange::Small);
            }
        }
        if step.is_zero() {
            return Err(rat_payload("ValueError", "range() arg 3 must not be zero".to_string()));
        }
        Ok(RatIntRange::Big(start, stop, step))
    }

    fn rat_len(&self) -> RatInt {
        match self {
            RatIntRange::Small(r) => RatSmall(r.rat_len()),
            RatIntRange::Big(start, stop, step) => {
                let count = -big_rat_floordiv(start - stop, step);
                if count.is_negative() { RatSmall(0) } else { count }
            }
        }
    }
}

impl RatShow for RatIntRange {
    fn rat_repr(&self) -> String {
        match self {
            RatIntRange::Small(r) => r.rat_repr(),
            RatIntRange::Big(a, b, RatSmall(1)) => format!("range({}, {})", a, b),
            RatIntRange::Big(a, b, c) => format!("range({}, {}, {})", a, b, c),
        }
    }
}

impl Iterator for RatIntRange {
    type Item = RatInt;
    #[inline]
    fn next(&mut self) -> Option<RatInt> {
        match self {
            RatIntRange::Small(r) => r.next().map(RatSmall),
            RatIntRange::Big(now, stop, step) => {
                let is_done = if step.is_negative() { now <= stop } else { now >= stop };
                if is_done {
                    return None;
                }
                let next = &*now + &*step;
                Some(std::mem::replace(now, next))
            }
        }
    }
}

fn big_rat_range_or(start: RatInt, stop: RatInt, step: RatInt) -> Result<RatIntRange, RatPayload> {
    RatIntRange::new_or(start, stop, step)
}

fn big_rat_range(start: RatInt, stop: RatInt, step: RatInt) -> RatIntRange {
    RatIntRange::new(start, stop, step)
}

#[cold]
#[inline(never)]
fn rat_big_not_small() -> i64 {
    rat_ok(RatSmall(i64::MAX).shifted_left(1).small_or())
}

/// The number for a function of the runtime that takes 64 bits.
trait RatAsSmall {
    fn small(&self) -> i64;
    fn near(&self) -> i64;
}

impl RatAsSmall for i64 {
    #[inline(always)]
    fn small(&self) -> i64 { *self }
    #[inline(always)]
    fn near(&self) -> i64 { *self }
}

impl RatAsSmall for RatInt {
    #[inline(always)]
    fn small(&self) -> i64 {
        if let RatSmall(n) = self { *n } else { rat_big_not_small() }
    }
    #[inline(always)]
    fn near(&self) -> i64 {
        if let RatSmall(n) = self { *n } else { rat_big_slow(self.view(), RatIntView::Small(0), |a, _| a.nearest()) }
    }
}

impl RatAsSmall for &RatInt {
    #[inline(always)]
    fn small(&self) -> i64 { (**self).small() }
    #[inline(always)]
    fn near(&self) -> i64 { (**self).near() }
}

/// Numbers that are given as they are or by reference.
trait RatIntRef {
    fn int(&self) -> &RatInt;
}

impl RatIntRef for RatInt {
    #[inline(always)]
    fn int(&self) -> &RatInt { self }
}

impl RatIntRef for &RatInt {
    #[inline(always)]
    fn int(&self) -> &RatInt { self }
}

fn rat_big_divmod_or(a: &RatInt, b: &RatInt) -> Result<(RatInt, RatInt), RatPayload> {
    if b.is_zero() {
        return Err(rat_payload("ZeroDivisionError", "division by zero".to_string()));
    }
    Ok(a.big_divmod(b))
}

#[inline(always)]
fn big_rat_floordiv_or(a: impl RatIntRef, b: impl RatIntRef) -> Result<RatInt, RatPayload> {
    let (a, b) = (a.int(), b.int());
    if let (RatSmall(a), RatSmall(b)) = (a, b) {
        if *b > 0 || *b < -1 {
            let (q, r) = (a.wrapping_div(*b), a.wrapping_rem(*b));
            return Ok(RatSmall(if r != 0 && (r < 0) != (*b < 0) { q - 1 } else { q }));
        }
    }
    rat_big_slow(a.view(), b.view(), |a, b| rat_big_divmod_or(a, b).map(|r| r.0))
}

#[inline(always)]
fn big_rat_floordiv(a: impl RatIntRef, b: impl RatIntRef) -> RatInt {
    rat_ok(big_rat_floordiv_or(a, b))
}

#[inline(always)]
fn big_rat_mod_or(a: impl RatIntRef, b: impl RatIntRef) -> Result<RatInt, RatPayload> {
    let (a, b) = (a.int(), b.int());
    if let (RatSmall(a), RatSmall(b)) = (a, b) {
        if *b != 0 {
            let r = a.wrapping_rem(*b);
            return Ok(RatSmall(if r != 0 && (r < 0) != (*b < 0) { r + *b } else { r }));
        }
    }
    rat_big_slow(a.view(), b.view(), |a, b| rat_big_divmod_or(a, b).map(|r| r.1))
}

#[inline(always)]
fn big_rat_mod(a: impl RatIntRef, b: impl RatIntRef) -> RatInt {
    rat_ok(big_rat_mod_or(a, b))
}

fn big_rat_divmod_or(a: impl RatIntRef, b: impl RatIntRef) -> Result<(RatInt, RatInt), RatPayload> {
    rat_big_divmod_or(a.int(), b.int())
}

fn big_rat_divmod(a: impl RatIntRef, b: impl RatIntRef) -> (RatInt, RatInt) {
    rat_ok(big_rat_divmod_or(a, b))
}

/// `a / b`, rounded once.
#[inline(always)]
fn big_rat_int_div_or(a: impl RatIntRef, b: impl RatIntRef) -> Result<f64, RatPayload> {
    let (a, b) = (a.int(), b.int());
    if let (RatSmall(x), RatSmall(y)) = (a, b) {
        if x.unsigned_abs() <= 1 << 53 && y.unsigned_abs() <= 1 << 53 {
            return rat_div_or(*x as f64, *y as f64);
        }
    }
    rat_big_slow(a.view(), b.view(), rat_big_int_div)
}

#[inline(always)]
fn big_rat_int_div(a: impl RatIntRef, b: impl RatIntRef) -> f64 {
    rat_ok(big_rat_int_div_or(a, b))
}

fn rat_big_int_div(a: &RatInt, b: &RatInt) -> Result<f64, RatPayload> {
    if b.is_zero() {
        return Err(rat_payload("ZeroDivisionError", "division by zero".to_string()));
    }
    let (mut x, mut y) = ([0], [0]);
    let ((an, x), (bn, y)) = (a.parts(&mut x), b.parts(&mut y));
    let shift = 66 + rat_big_bits(y) as i64 - rat_big_bits(x) as i64;
    let (q, r) = match shift > 0 {
        true => rat_big_divide(&rat_big_shl(x, shift as usize), y),
        false => rat_big_divide(x, &rat_big_shl(y, -shift as usize)),
    };
    let mut q = q;
    rat_big_trim(&mut q);
    let out = rat_big_float(&q, -shift, r.iter().any(|p| *p != 0));
    if out.is_infinite() {
        return Err(rat_payload("OverflowError", "integer division result too large for a float".to_string()));
    }
    Ok(if an != bn { -out } else { out })
}

fn rat_big_too_large<T>() -> Result<T, RatPayload> {
    Err(rat_payload("OverflowError", "the result has too many digits".to_string()))
}

/// The most bits that one number may have, which are 1 GB.
const RAT_BIG_LIMIT: u64 = 1 << 33;

#[inline(always)]
fn big_rat_shl_or(a: impl RatIntRef, count: impl RatIntRef) -> Result<RatInt, RatPayload> {
    let (a, count) = (a.int(), count.int());
    if let (RatSmall(a), RatSmall(count)) = (a, count) {
        if *count >= 0 && *count < 63 && (a << count) >> count == *a {
            return Ok(RatSmall(a << count));
        }
    }
    rat_big_slow(a.view(), count.view(), rat_big_shl_or)
}

fn rat_big_shl_or(a: &RatInt, count: &RatInt) -> Result<RatInt, RatPayload> {
    if count.is_negative() {
        return Err(rat_payload("ValueError", "negative shift count".to_string()));
    }
    match count {
        _ if a.is_zero() => Ok(RatSmall(0)),
        RatSmall(n) if (*n as u64) < RAT_BIG_LIMIT => Ok(a.shifted_left(*n as usize)),
        _ => rat_big_too_large(),
    }
}

#[inline(always)]
fn big_rat_shl(a: impl RatIntRef, count: impl RatIntRef) -> RatInt {
    rat_ok(big_rat_shl_or(a, count))
}

#[inline(always)]
fn big_rat_shr_or(a: impl RatIntRef, count: impl RatIntRef) -> Result<RatInt, RatPayload> {
    let (a, count) = (a.int(), count.int());
    if let (RatSmall(a), RatSmall(count @ 0..)) = (a, count) {
        return Ok(RatSmall(a >> count.min(&63)));
    }
    rat_big_slow(a.view(), count.view(), rat_big_shr_or)
}

fn rat_big_shr_or(a: &RatInt, count: &RatInt) -> Result<RatInt, RatPayload> {
    if count.is_negative() {
        return Err(rat_payload("ValueError", "negative shift count".to_string()));
    }
    let count = count.nearest();
    let RatInt::Big(b) = a else { return Ok(RatSmall(a.nearest() >> count.min(63))) };
    if !b.negative {
        return Ok(RatInt::of(false, rat_big_shr(&b.parts, count as usize)));
    }
    // Rounds down, so it is `~(~a >> count)`.
    let RatInt::Big(b) = !a.clone() else { return Ok(RatSmall(-1)) };
    Ok(!RatInt::of(false, rat_big_shr(&b.parts, count as usize)))
}

#[inline(always)]
fn big_rat_shr(a: impl RatIntRef, count: impl RatIntRef) -> RatInt {
    rat_ok(big_rat_shr_or(a, count))
}

fn big_rat_ipow_or(base: impl RatIntRef, exp: impl RatIntRef) -> Result<RatInt, RatPayload> {
    let (base, exp) = (base.int(), exp.int());
    if let (RatSmall(b), RatSmall(e)) = (base, exp) {
        if let Some(n) = u32::try_from(*e).ok().and_then(|e| b.checked_pow(e)) {
            return Ok(RatSmall(n));
        }
    }
    rat_big_slow(base.view(), exp.view(), rat_big_ipow_or)
}

fn rat_big_ipow_or(base: &RatInt, exp: &RatInt) -> Result<RatInt, RatPayload> {
    if exp.is_negative() {
        return rat_ipow_or(1, -1).map(RatSmall);
    }
    match (base, exp) {
        (RatSmall(0 | 1), _) => Ok(base.clone()),
        (RatSmall(-1), _) => Ok(RatSmall(if exp.is_odd() { -1 } else { 1 })),
        (_, RatSmall(e)) if (base.bits() as u64 - 1).saturating_mul(*e as u64) < RAT_BIG_LIMIT => {
            Ok(base.power(*e as u64))
        }
        _ => rat_big_too_large(),
    }
}

fn big_rat_ipow(base: impl RatIntRef, exp: impl RatIntRef) -> RatInt {
    rat_ok(big_rat_ipow_or(base, exp))
}

fn big_rat_pow_mod_or(base: RatInt, exponent: RatInt, modulus: RatInt) -> Result<RatInt, RatPayload> {
    if let (RatSmall(b), RatSmall(e), RatSmall(m)) = (&base, &exponent, &modulus) {
        return rat_pow_mod_or(*b, *e, *m).map(RatSmall);
    }
    if modulus.is_zero() {
        return rat_pow_mod_or(0, 0, 0).map(RatSmall);
    }
    let m = modulus.clone().abs();
    let mut base = big_rat_mod(&base, &m);
    if exponent.is_negative() {
        let (mut a, mut b, mut x, mut y) = (base, m.clone(), RatSmall(1), RatSmall(0));
        while !b.is_zero() {
            let (q, r) = big_rat_divmod(&a, &b);
            let next = &x - &(&q * &y);
            (a, b, x, y) = (b, r, y, next);
        }
        if a != RatSmall(1) {
            let text = "base is not invertible for the given modulus".to_string();
            return Err(rat_payload("ValueError", text));
        }
        base = big_rat_mod(&x, &m);
    }
    let mut out = big_rat_mod(RatSmall(1), &m);
    let mut space = [0];
    let (_, parts) = exponent.parts(&mut space);
    for i in (0..rat_big_bits(parts)).rev() {
        out = big_rat_mod(&out * &out, &m);
        if parts[i / 64] >> (i % 64) & 1 == 1 {
            out = big_rat_mod(&out * &base, &m);
        }
    }
    Ok(if modulus.is_negative() && !out.is_zero() { &out + &modulus } else { out })
}

fn big_rat_pow_mod(base: RatInt, exponent: RatInt, modulus: RatInt) -> RatInt {
    rat_ok(big_rat_pow_mod_or(base, exponent, modulus))
}

fn big_rat_parse_int_or(s: &str) -> Result<RatInt, RatPayload> {
    match rat_parse_int_or(s) {
        Ok(n) => Ok(RatSmall(n)),
        Err(e) => {
            let text = rat_number_text(s).unwrap_or_default();
            let digits = text.strip_prefix(['+', '-']).unwrap_or(&text);
            if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
                return Err(e);
            }
            Ok(RatInt::read(text.starts_with('-'), digits, 10))
        }
    }
}

fn big_rat_parse_int(s: &str) -> RatInt {
    rat_ok(big_rat_parse_int_or(s))
}

/// A float that isn't infinite or NaN, without what is after the point.
fn rat_big_of_float(x: f64) -> RatInt {
    if x.abs() < 9223372036854775808.0 {
        return RatSmall(x as i64);
    }
    let bits = x.to_bits();
    let size = bits & ((1 << 52) - 1) | 1 << 52;
    RatInt::of(x < 0.0, rat_big_shl(&[size], (bits >> 52 & 2047) as usize - 1075))
}

fn big_rat_float_to_int_or(x: f64) -> Result<RatInt, RatPayload> {
    if x.is_finite() { Ok(rat_big_of_float(x)) } else { rat_float_to_int_or(x).map(RatSmall) }
}

#[inline]
fn big_rat_float_to_int(x: f64) -> RatInt {
    rat_ok(big_rat_float_to_int_or(x))
}

fn rat_big_float_to_int(x: f64) -> RatInt {
    big_rat_float_to_int(x)
}

fn big_rat_round_int_digits(x: RatInt, digits: RatInt) -> RatInt {
    if !digits.is_negative() {
        return x;
    }
    let count = -digits.nearest().max(-i64::MAX);
    if count as u64 > x.bits() as u64 {
        return RatSmall(0);
    }
    let p = RatSmall(10).power(count as u64);
    let (q, rest) = big_rat_divmod(&x, &p);
    let twice = &rest + &rest;
    let up = twice > p || twice == p && q.is_odd();
    &(if up { &q + &RatSmall(1) } else { q }) * &p
}

fn big_rat_format_int(n: impl RatIntRef, f: &RatFormat) -> String {
    let n = n.int();
    if let RatSmall(n) = n {
        return rat_format_int(*n, f);
    }
    let (prefix, digits) = match f.kind {
        'b' => ("0b", n.digits(2)),
        'o' => ("0o", n.digits(8)),
        'x' => ("0x", n.digits(16)),
        'X' => ("0X", n.digits(16).to_uppercase()),
        'c' => rat_raise("OverflowError", format!("{} isn't the number of a character", n)),
        _ => ("", n.digits(10)),
    };
    rat_format_number(n.is_negative(), if f.prefix { prefix } else { "" }, &digits, "", f)
}

fn big_rat_format_any_int_or(n: RatInt, spec: String) -> Result<String, RatPayload> {
    if spec.is_empty() {
        return Ok(n.to_string());
    }
    let f = rat_format_spec(&spec, "int")?;
    let is_float = matches!(f.kind, 'e' | 'E' | 'f' | 'F' | 'g' | 'G' | '%');
    Ok(if is_float { rat_format_float(n.float_or()?, &f) } else { big_rat_format_int(n, &f) })
}

fn big_rat_format_any_int(n: RatInt, spec: String) -> String {
    rat_ok(big_rat_format_any_int_or(n, spec))
}

/// `bin(n)`, `oct(n)` and `hex(n)`
fn rat_big_radix(n: RatInt, prefix: &str, radix: u32) -> String {
    format!("{}{}{}", if n.is_negative() { "-" } else { "" }, prefix, n.digits(radix))
}

fn big_rat_int_bit_length(n: RatInt) -> RatInt {
    RatSmall(n.bits() as i64)
}

fn big_rat_int_bit_count(n: RatInt) -> RatInt {
    let mut space = [0];
    RatSmall(n.parts(&mut space).1.iter().map(|p| p.count_ones() as i64).sum())
}

fn big_rat_hash_all(parts: &[RatInt]) -> RatInt {
    RatSmall(rat_hash_all(&parts.iter().map(|n| n.wrapped()).collect::<Vec<_>>()))
}

fn big_rat_enumerate<T>(items: impl Iterator<Item = T>, start: RatInt) -> Vec<(RatInt, T)> {
    items.enumerate().map(|(i, x)| (&start + &RatSmall(i as i64), x)).collect()
}
// --- bytes

fn big_rat_bytes_of(items: impl Iterator<Item = RatInt>) -> RatBytes {
    rat_bytes_of(items.map(|n| n.nearest()))
}

fn big_rat_bytes_items(b: &RatBytes) -> impl Iterator<Item = RatInt> {
    rat_bytes_items(b).map(RatSmall)
}

fn big_rat_byte(n: RatInt) -> u8 {
    rat_byte(n.nearest())
}

fn big_rat_int_from_bytes(data: &[u8], order: &str, signed: bool) -> RatInt {
    let mut data = data.to_vec();
    if rat_is_big(order) {
        data.reverse();
    }
    let fill = if signed && data.last().is_some_and(|b| *b > 127) { 255 } else { 0 };
    data.resize((data.len() / 8 + 1) * 8, fill);
    let part = |b: &[u8]| b.iter().rev().fold(0, |n, b| n << 8 | *b as u64);
    RatInt::of_twos(data.chunks(8).map(part).collect())
}

fn big_rat_int_to_bytes(n: impl RatIntRef, length: impl RatAsSmall, order: &str, signed: bool) -> RatBytes {
    let (n, length) = (n.int(), length.small());
    if let RatSmall(n) = n {
        return rat_int_to_bytes(*n, length, order, signed);
    }
    // Reports the wrong arguments that a small number would report too.
    rat_int_to_bytes(if n.is_negative() { -1 } else { 0 }, length, order, signed);
    let bits = if n.is_negative() { (!n.clone()).bits() } else { n.bits() } + signed as usize;
    if bits > length as usize * 8 {
        rat_raise("OverflowError", "int too big to convert".to_string());
    }
    let mut out: Vec<u8> = n.twos(length as usize / 8 + 1).iter().flat_map(|p| p.to_le_bytes()).collect();
    out.truncate(length as usize);
    if rat_is_big(order) {
        out.reverse();
    }
    rat_bytes(out)
}
// --- json

impl RatJson for RatInt {
    fn write_json(&self, w: &mut RatJsonWriter) {
        w.out.push_str(&self.to_string());
    }
    fn json_key(&self) -> String {
        self.to_string()
    }
}
// --- end
