//! `a[...]`: parts of arrays, as views where NumPy gives views.

use crate::*;

enum Part { One(i64), Slice(Option<i64>, Option<i64>, i64), New, Dots, Many(Arr) }

fn whole(v: &V) -> Option<i64> {
    match v {
        V::Int(n) => Some(*n),
        V::Num(x) if x.dt.is_int() => Some(x.i()),
        V::Arr(a) if a.ndim() == 0 && a.dt.is_int() => Some(a.vi()[0]),
        _ => None,
    }
}

fn wrong_index() -> Error {
    Error("IndexError", "only integers, slices (`:`), ellipsis (`...`), numpy.newaxis (`None`) and integer or boolean arrays are valid indices".to_string())
}

fn part(k: &V, out: &mut Vec<Part>) -> Res<()> {
    if let Some(n) = whole(k) {
        out.push(Part::One(n));
        return Ok(());
    }
    out.push(match k {
        V::None => Part::New,
        V::Dots => Part::Dots,
        V::Slice(s) => {
            let get = |v: &V| match v {
                V::None => Ok(None),
                v => whole(v).map(Some).ok_or(Error("TypeError", "slice indices must be integers or None or have an __index__ method".to_string())),
            };
            let step = get(&s[2])?.unwrap_or(1);
            if step == 0 {
                fail!("ValueError", "slice step cannot be zero");
            }
            Part::Slice(get(&s[0])?, get(&s[1])?, step)
        }
        V::Arr(_) | V::List(_) | V::Ints(_) | V::Floats(_) | V::Tuple(_) | V::Bool(_) | V::Num(_) => {
            let a = array(k, None)?;
            if a.dt == DT::Bool {
                // A mask picks the places where it is true, in as many dimensions as it has.
                if a.ndim() == 0 {
                    fail!("IndexError", "Rat's own numpy can't use one bool as an index");
                }
                out.extend(nonzero(&a).into_iter().map(Part::Many));
                return Ok(());
            }
            if a.size() == 0 || a.dt.is_int() { Part::Many(a.to(DT::I64)) } else { return Err(wrong_index()) }
        }
        _ => return Err(wrong_index()),
    });
    Ok(())
}

pub fn nonzero(a: &Arr) -> Vec<Arr> {
    let truth: Vec<bool> = if a.dt.is_float() { a.vf().iter().map(|x| *x != 0.0).collect() } else { a.vi().iter().map(|x| *x != 0).collect() };
    let mut out = vec![Vec::new(); a.ndim()];
    if a.ndim() == 1 {
        out[0].extend(truth.iter().enumerate().filter(|(_, t)| **t).map(|(i, _)| i as i64));
    } else {
        let strides = strides_of(&a.shape);
        for (i, _) in truth.iter().enumerate().filter(|(_, t)| **t) {
            for (d, o) in out.iter_mut().enumerate() {
                o.push(((i / strides[d] as usize) % a.shape[d]) as i64);
            }
        }
    }
    out.into_iter().map(Arr::list_i).collect()
}

/// Do the masks in `keys` have the size of the array?
fn check_masks(a: &Arr, keys: &[V]) -> Res<()> {
    let is_mask = |k: &V| match k {
        V::Arr(m) if m.dt == DT::Bool => Some(m.shape.clone()),
        V::List(xs) if matches!(xs.first(), Some(V::Bool(_))) => Some(vec![xs.len()]),
        V::List(xs) if matches!(xs.first(), Some(V::Num(x)) if x.dt == DT::Bool) => Some(vec![xs.len()]),
        _ => None,
    };
    let takes = |k: &V| is_mask(k).map_or(if matches!(k, V::None | V::Dots) { 0 } else { 1 }, |s| s.len());
    let total: usize = keys.iter().map(takes).sum();
    let mut d = 0;
    for k in keys {
        if let Some(shape) = is_mask(k) {
            for (i, n) in shape.iter().enumerate() {
                match a.shape.get(d + i) {
                    Some(m) if m == n => {}
                    Some(m) => fail!("IndexError", "boolean index did not match indexed array along axis {}; size of axis is {} but size of corresponding boolean axis is {}", d + i, m, n),
                    None => fail!("IndexError", "too many indices for array: array is {}-dimensional, but {} were indexed", a.ndim(), total),
                }
            }
        }
        d += if matches!(k, V::Dots) { a.ndim().saturating_sub(total) } else { takes(k) };
    }
    Ok(())
}

pub fn slice_len(start: Option<i64>, stop: Option<i64>, step: i64, n: usize) -> (i64, usize) {
    let n = n as i64;
    let clip = |x: i64, least: i64, most: i64| (if x < 0 { x + n } else { x }).clamp(least, most);
    if step > 0 {
        let a = start.map_or(0, |x| clip(x, 0, n));
        let b = stop.map_or(n, |x| clip(x, 0, n));
        (a, if b > a { ((b - a - 1) / step + 1) as usize } else { 0 })
    } else {
        let a = start.map_or(n - 1, |x| clip(x, -1, n - 1));
        let b = stop.map_or(-1, |x| clip(x, -1, n - 1));
        (a, if a > b { ((a - b - 1) / step.unsigned_abs() as i64 + 1) as usize } else { 0 })
    }
}

fn place(i: i64, axis: usize, n: usize) -> Res<isize> {
    let at = if i < 0 { i + n as i64 } else { i };
    if at < 0 || at >= n as i64 {
        fail!("IndexError", "index {} is out of bounds for axis {} with size {}", i, axis, n);
    }
    Ok(at as isize)
}

/// What an index names: a view, or a list of places with the shape of the result.
pub enum Found { View(Arr), Places(Vec<isize>, Vec<usize>) }

pub fn find(a: &Arr, key: &V) -> Res<Found> {
    let one = [key.clone()];
    let keys: &[V] = if let V::Tuple(ks) = key { ks } else { &one };
    check_masks(a, keys)?;
    let mut parts = Vec::with_capacity(keys.len());
    for k in keys {
        part(k, &mut parts)?;
    }
    let used = parts.iter().filter(|p| !matches!(p, Part::New | Part::Dots)).count();
    if used > a.ndim() {
        fail!("IndexError", "too many indices for array: array is {}-dimensional, but {} were indexed", a.ndim(), used);
    }
    if parts.iter().filter(|p| matches!(p, Part::Dots)).count() > 1 {
        fail!("IndexError", "an index can only have a single ellipsis ('...')");
    }
    if !parts.iter().any(|p| matches!(p, Part::Dots)) {
        parts.push(Part::Dots);
    }
    let has_many = parts.iter().any(|p| matches!(p, Part::Many(_)));
    let (mut shape, mut strides, mut offset, mut d) = (Vec::new(), Vec::new(), a.offset, 0);
    // The arrays of indices, each with its step and size, and where their dimensions go.
    let mut many: Vec<(Arr, isize, usize, usize)> = Vec::new();
    let (mut first, mut last, mut apart) = (None, 0usize, false);
    for (at, p) in parts.into_iter().enumerate() {
        let is_array = matches!(p, Part::Many(_)) || has_many && matches!(p, Part::One(_));
        if is_array {
            if first.is_none() { first = Some(shape.len()); } else if last + 1 != at { apart = true; }
            last = at;
        }
        match p {
            Part::One(i) if has_many => {
                many.push((Arr::num(Num::int(DT::I64, i)), a.strides[d], a.shape[d], d));
                d += 1;
            }
            Part::One(i) => {
                offset += place(i, d, a.shape[d])? * a.strides[d];
                d += 1;
            }
            Part::Many(m) => {
                many.push((m, a.strides[d], a.shape[d], d));
                d += 1;
            }
            Part::Slice(start, stop, step) => {
                let (from, n) = slice_len(start, stop, step, a.shape[d]);
                if n > 0 { offset += from as isize * a.strides[d]; }
                shape.push(n);
                strides.push(a.strides[d] * step as isize);
                d += 1;
            }
            Part::New => {
                shape.push(1);
                strides.push(0);
            }
            Part::Dots => {
                for _ in 0..a.ndim() - used {
                    shape.push(a.shape[d]);
                    strides.push(a.strides[d]);
                    d += 1;
                }
            }
        }
    }
    let rest = a.view(shape, strides, offset);
    if many.is_empty() {
        return Ok(Found::View(rest));
    }
    let shapes: Vec<&[usize]> = many.iter().map(|m| m.0.shape.as_slice()).collect();
    let common = match common_shape(&shapes) {
        Ok(s) => s,
        Err(_) => {
            let all: Vec<String> = shapes.iter().map(|s| shape_text(s).replace(' ', "")).collect();
            fail!("IndexError", "shape mismatch: indexing arrays could not be broadcast together with shapes {} ", all.join(" "));
        }
    };
    let mut picked = vec![0isize; count(&common)?];
    for (m, step, n, axis) in &many {
        let m = m.broadcast(&common)?;
        for (o, i) in picked.iter_mut().zip(m.i_in(&m.read()).iter()) {
            *o += place(*i, *axis, *n)? * step;
        }
    }
    let at = if apart { 0 } else { first.unwrap_or(0) };
    // The dimensions in front of the picked ones run slower, those behind faster.
    let front = rest.view(rest.shape[..at].to_vec(), rest.strides[..at].to_vec(), rest.offset).places();
    let back = rest.view(rest.shape[at..].to_vec(), rest.strides[at..].to_vec(), 0).places();
    let mut places = Vec::with_capacity(front.len() * picked.len() * back.len());
    for f in &front {
        for p in &picked {
            places.extend(back.iter().map(|b| f + p + b));
        }
    }
    let shape = [&rest.shape[..at], &common, &rest.shape[at..]].concat();
    Ok(Found::Places(places, shape))
}

pub fn take_places(a: &Arr, places: &[isize], shape: Vec<usize>) -> Arr {
    match &*a.read() {
        Data::F(xs) => Arr::floats(places.iter().map(|p| xs[*p as usize]).collect(), a.dt, shape),
        Data::I(xs) => Arr::ints(places.iter().map(|p| xs[*p as usize]).collect(), a.dt, shape),
        Data::S(xs) => Arr::new(Data::S(places.iter().map(|p| xs[*p as usize].clone()).collect()), a.dt, shape),
    }
}

impl Arr {
    /// Is there an item that both arrays have?
    pub fn is_same_data(&self, other: &Arr) -> bool {
        if !Arc::ptr_eq(&self.buf, &other.buf) {
            return false;
        }
        let own: std::collections::HashSet<_> = self.places().into_iter().collect();
        other.places().iter().any(|p| own.contains(p))
    }
    /// The place of `a[i]` in an array with one dimension.
    #[inline]
    fn single(&self, i: i64) -> Option<usize> {
        let [n] = self.shape[..] else { return None };
        let at = if i < 0 { i + n as i64 } else { i };
        (at >= 0 && at < n as i64).then(|| (self.offset + at as isize * self.strides[0]) as usize)
    }
    /// The place of `a[i, j]`.
    #[inline]
    fn double(&self, i: i64, j: i64) -> Option<usize> {
        let [n, m] = self.shape[..] else { return None };
        let i = if i < 0 { i + n as i64 } else { i };
        let j = if j < 0 { j + m as i64 } else { j };
        let is_in = i >= 0 && i < n as i64 && j >= 0 && j < m as i64;
        is_in.then(|| (self.offset + i as isize * self.strides[0] + j as isize * self.strides[1]) as usize)
    }
    #[inline]
    fn number_at(&self, at: usize) -> Option<Num> {
        match &*self.read() {
            Data::F(xs) => Some(Num::float(self.dt, xs[at])),
            Data::I(xs) => Some(Num::int(self.dt, xs[at])),
            Data::S(_) => None,
        }
    }
    /// `a[i]`, if that is one number.
    #[inline]
    pub fn quick(&self, i: i64) -> Option<Num> { self.number_at(self.single(i)?) }
    /// `a[i, j]`, if that is one number.
    #[inline]
    pub fn quick2(&self, i: i64, j: i64) -> Option<Num> { self.number_at(self.double(i, j)?) }
    #[inline]
    fn put_at(&self, at: usize, x: Num) -> bool {
        match &mut *self.write() {
            Data::F(xs) => xs[at] = if self.dt == DT::F32 { x.f() as f32 as f64 } else { x.f() },
            Data::I(xs) if !x.dt.is_float() && self.dt == DT::I64 => xs[at] = x.i(),
            _ => return false,
        }
        true
    }
    /// `a[i] = x`, if that is one number. Gives whether it is done.
    #[inline]
    pub fn quick_set(&self, i: i64, x: Num) -> bool { self.single(i).is_some_and(|at| self.put_at(at, x)) }
    #[inline]
    pub fn quick_set2(&self, i: i64, j: i64, x: Num) -> bool { self.double(i, j).is_some_and(|at| self.put_at(at, x)) }

    pub fn get(&self, key: &V) -> Res {
        Ok(match find(self, key)? {
            Found::View(v) if v.ndim() == 0 && !matches!(key, V::Dots) => v.out(),
            Found::View(v) => V::Arr(v),
            Found::Places(places, shape) => take_places(self, &places, shape).out(),
        })
    }
    pub fn set(&self, key: &V, x: &V) -> Res<()> {
        let x = match x {
            // The number has to fit the type of the array.
            V::Int(n) if self.dt.is_int() => Arr::num(Num::int(self.dt, int_in(*n, self.dt)?)),
            V::Float(x) if x.is_nan() && self.dt.is_int() => fail!("ValueError", "cannot convert float NaN to integer"),
            V::Float(x) if x.is_infinite() && self.dt.is_int() => fail!("OverflowError", "cannot convert float infinity to integer"),
            V::Str(s) if !self.dt.is_str() => parse_texts(&Arr::texts(vec![s.clone()], vec![]), self.dt)?,
            x => array(x, None)?,
        };
        match find(self, key)? {
            Found::View(v) => {
                if v.ndim() == 0 && x.size() != 1 {
                    fail!("ValueError", "setting an array element with a sequence.");
                }
                v.assign(&x)
            }
            Found::Places(places, shape) => {
                if x.size() != 1 && x.shape != shape && x.broadcast(&shape).is_err() {
                    if let ([n], [m]) = (&x.shape[..], &shape[..]) {
                        fail!("ValueError", "NumPy boolean array indexing assignment cannot assign {} input values to the {} output values where the mask is true", n, m);
                    }
                    fail!("ValueError", "shape mismatch: value array of shape {} could not be broadcast to indexing result of shape {}", shape_text(&x.shape).replace(' ', ""), shape_text(&shape).replace(' ', ""));
                }
                // An array with these items, whose items then go to their places.
                let new = Arr::new(Data::zeros(self.dt, places.len()), self.dt, shape);
                new.assign(&x)?;
                let new = new.read();
                match (&mut *self.write(), &*new) {
                    (Data::F(d), Data::F(xs)) => places.iter().zip(xs).for_each(|(p, x)| d[*p as usize] = *x),
                    (Data::I(d), Data::I(xs)) => places.iter().zip(xs).for_each(|(p, x)| d[*p as usize] = *x),
                    (Data::S(d), Data::S(xs)) => places.iter().zip(xs).for_each(|(p, x)| d[*p as usize] = x.clone()),
                    _ => {}
                }
                Ok(())
            }
        }
    }
    /// The parts along the first dimension.
    pub fn items(&self) -> Res<Vec<V>> {
        if self.ndim() == 0 {
            fail!("TypeError", "iteration over a 0-d array");
        }
        if self.ndim() == 1 {
            return Ok(match self.dt {
                d if d.is_float() => self.vf().into_iter().map(|x| V::Num(Num::float(d, x))).collect(),
                DT::Str(_) => self.vs().into_iter().map(V::Text).collect(),
                d => self.vi().into_iter().map(|x| V::Num(Num::int(d, x))).collect(),
            });
        }
        Ok((0..self.shape[0]).map(|i| V::Arr(self.row(i))).collect())
    }
    pub fn row(&self, i: usize) -> Arr {
        self.view(self.shape[1..].to_vec(), self.strides[1..].to_vec(), self.offset + i as isize * self.strides[0])
    }
}
