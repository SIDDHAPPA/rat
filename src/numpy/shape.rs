//! Shapes: other views of an array, and arrays made of several.

use crate::*;

pub fn permute(a: &Arr, order: &[usize]) -> Arr {
    a.view(order.iter().map(|i| a.shape[*i]).collect(), order.iter().map(|i| a.strides[*i]).collect(), a.offset)
}

pub fn transpose(a: &Arr) -> Arr { permute(a, &(0..a.ndim()).rev().collect::<Vec<_>>()) }

pub fn reshape(a: &Arr, shape: Vec<usize>) -> Res<Arr> {
    if count(&shape)? != a.size() {
        fail!("ValueError", "cannot reshape array of size {} into shape {}", a.size(), shape_text(&shape).replace(' ', ""));
    }
    if a.is_contiguous() {
        let strides = strides_of(&shape);
        return Ok(a.view(shape, strides, a.offset));
    }
    // A step that is the same everywhere stays a view, as in `a[::2].reshape(2, 2)`.
    if let [_] = a.shape[..] {
        let strides = strides_of(&shape).into_iter().map(|s| s * a.strides[0]).collect();
        return Ok(a.view(shape, strides, a.offset));
    }
    // Dimensions of 1 in other places don't change where the items are.
    let real = |s: &[usize], t: &[isize]| s.iter().zip(t).filter(|(n, _)| **n != 1).map(|(n, t)| (*n, *t)).collect::<Vec<_>>();
    let old = real(&a.shape, &a.strides);
    if shape.iter().copied().filter(|n| *n != 1).eq(old.iter().map(|o| o.0)) {
        let mut left = old.iter();
        let strides = shape.iter().map(|n| if *n == 1 { 0 } else { left.next().map_or(0, |o| o.1) }).collect();
        return Ok(a.view(shape, strides, a.offset));
    }
    let new = a.copy();
    Ok(new.view(shape.clone(), strides_of(&shape), 0))
}

/// The shape of a `reshape(...)`, where one part can be -1.
pub fn full_shape(parts: &[i64], size: usize) -> Res<Vec<usize>> {
    let open = parts.iter().filter(|n| **n < 0).count();
    if open > 1 {
        fail!("ValueError", "can only specify one unknown dimension");
    }
    let known: i64 = parts.iter().filter(|n| **n >= 0).product();
    if open == 1 && (known == 0 || size as i64 % known != 0) {
        let all: Vec<String> = parts.iter().map(|n| n.to_string()).collect();
        fail!("ValueError", "cannot reshape array of size {} into shape ({}{})", size, all.join(","), if all.len() == 1 { "," } else { "" });
    }
    Ok(parts.iter().map(|n| if *n < 0 { size / known as usize } else { *n as usize }).collect())
}

/// The items of `parts` one after another.
pub fn join(parts: &[Arr], dt: DT, shape: Vec<usize>) -> Arr {
    let n = shape.iter().product();
    if dt.is_str() {
        return Arr::new(Data::S(parts.iter().flat_map(|p| p.vs()).collect()), dt, shape);
    }
    if dt.is_float() {
        let mut out = Vec::with_capacity(n);
        parts.iter().for_each(|p| out.extend_from_slice(&p.f_in(&p.read())));
        return Arr::floats(out, dt, shape);
    }
    let mut out = Vec::with_capacity(n);
    parts.iter().for_each(|p| out.extend_from_slice(&p.i_in(&p.read())));
    Arr::ints(out, dt, shape)
}

pub fn common_type(parts: &[Arr]) -> Res<DT> {
    if parts.iter().any(|p| p.dt.is_str()) && parts.iter().any(|p| !p.dt.is_str()) {
        fail!("TypeError", "Rat's own numpy can't join arrays of text and of numbers");
    }
    parts[1..].iter().try_fold(parts[0].dt, |t, p| t.join(p.dt))
}

pub fn concatenate(parts: &[Arr], axis: i64) -> Res<Arr> {
    let Some(first) = parts.first() else { fail!("ValueError", "need at least one array to concatenate") };
    if first.ndim() == 0 {
        fail!("ValueError", "zero-dimensional arrays cannot be concatenated");
    }
    let axis = first.axis(axis)?;
    let mut shape = first.shape.clone();
    shape[axis] = 0;
    for (i, p) in parts.iter().enumerate() {
        if p.ndim() != first.ndim() {
            fail!("ValueError", "all the input arrays must have same number of dimensions, but the array at index 0 has {} dimension(s) and the array at index {} has {} dimension(s)", first.ndim(), i, p.ndim());
        }
        for d in (0..first.ndim()).filter(|d| *d != axis) {
            if p.shape[d] != first.shape[d] {
                fail!("ValueError", "all the input array dimensions except for the concatenation axis must match exactly, but along dimension {}, the array at index 0 has size {} and the array at index {} has size {}", d, first.shape[d], i, p.shape[d]);
            }
        }
        shape[axis] += p.shape[axis];
    }
    let dt = common_type(parts)?;
    if axis == 0 {
        return Ok(join(parts, dt, shape));
    }
    let new = Arr::new(Data::zeros(dt, count(&shape)?), dt, shape);
    let mut at = 0;
    for p in parts {
        let mut shape = new.shape.clone();
        shape[axis] = p.shape[axis];
        new.view(shape, new.strides.clone(), at as isize * new.strides[axis]).assign(p)?;
        at += p.shape[axis];
    }
    Ok(new)
}

/// `a` with a new dimension of 1 in front of dimension `axis`.
pub fn expand(a: &Arr, axis: usize) -> Arr {
    let (mut shape, mut strides) = (a.shape.clone(), a.strides.clone());
    shape.insert(axis, 1);
    strides.insert(axis, 0);
    a.view(shape, strides, a.offset)
}

pub fn stack(parts: &[Arr], axis: i64) -> Res<Arr> {
    let Some(first) = parts.first() else { fail!("ValueError", "need at least one array to stack") };
    if parts.iter().any(|p| p.shape != first.shape) {
        fail!("ValueError", "all input arrays must have the same shape");
    }
    let at = axis_in(axis, first.ndim() + 1)?;
    concatenate(&parts.iter().map(|p| expand(p, at)).collect::<Vec<_>>(), at as i64)
}

pub fn at_least(a: &Arr, d: usize) -> Arr {
    let mut a = a.clone();
    while a.ndim() < d {
        // The third dimension comes at the end.
        a = expand(&a, if a.ndim() == 2 { 2 } else { 0 });
    }
    a
}

pub fn flip(a: &Arr, gone: &[usize]) -> Arr {
    let (mut strides, mut offset) = (a.strides.clone(), a.offset);
    for d in gone {
        offset += (a.shape[*d].max(1) - 1) as isize * strides[*d];
        strides[*d] = -strides[*d];
    }
    a.view(a.shape.clone(), strides, offset)
}

/// The part of `a` from `from` to `to` in dimension `axis`.
pub fn part(a: &Arr, axis: usize, from: usize, to: usize) -> Arr {
    let mut shape = a.shape.clone();
    shape[axis] = to.saturating_sub(from);
    a.view(shape, a.strides.clone(), a.offset + from as isize * a.strides[axis])
}

/// Picks `at` along `axis`.
pub fn take(a: &Arr, at: &[i64], axis: usize) -> Res<Arr> {
    let mut key = vec![V::Slice(Box::new([V::None, V::None, V::None])); axis];
    key.push(V::Arr(Arr::list_i(at.to_vec())));
    array(&a.get(&V::Tuple(key))?, None)
}

pub fn roll(a: &Arr, by: i64, axis: usize) -> Res<Arr> {
    let n = a.shape[axis];
    if n == 0 {
        return Ok(a.copy());
    }
    let by = by.rem_euclid(n as i64) as usize;
    concatenate(&[part(a, axis, n - by, n), part(a, axis, 0, n - by)], axis as i64)
}

pub fn tile(a: &Arr, times: &[i64]) -> Res<Arr> {
    let mut a = a.clone();
    let mut times = times.to_vec();
    while a.ndim() < times.len() { a = expand(&a, 0); }
    while times.len() < a.ndim() { times.insert(0, 1); }
    let mut out = a.copy();
    for (axis, n) in times.iter().enumerate() {
        out = match n {
            1 => out,
            n if *n <= 0 => part(&out, axis, 0, 0).copy(),
            n => concatenate(&vec![out; *n as usize], axis as i64)?,
        };
    }
    Ok(out)
}
