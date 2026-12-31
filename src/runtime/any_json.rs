
fn rat_json_any(v: &RatJsonValue) -> RatJsonRead<'_, RatAny> {
    Ok(match v {
        RatJsonValue::Null => RatAny::None,
        RatJsonValue::Bool(b) => RatAny::Bool(*b),
        RatJsonValue::Int(n) => RatAny::Int(*n),
        RatJsonValue::Float(x) => RatAny::Float(*x),
        RatJsonValue::Str(s) => RatAny::Str(s.clone()),
        RatJsonValue::List(xs) => RatAny::List(RatAnyCell::new(xs.iter().map(rat_json_any).collect::<Result<_, _>>()?)),
        RatJsonValue::Dict(entries) => {
            let mut out = RatDict::default();
            for (k, v) in entries {
                out.insert(RatAny::Str(k.clone()), rat_json_any(v)?);
            }
            RatAny::Dict(RatAnyCell::new(out))
        }
    })
}

impl RatJson for RatAny {
    fn write_json(&self, w: &mut RatJsonWriter) {
        match self {
            RatAny::None => ().write_json(w),
            RatAny::Bool(x) => x.write_json(w),
            RatAny::Int(x) => x.write_json(w),
            RatAny::Float(x) => x.write_json(w),
            RatAny::Str(x) => x.write_json(w),
            RatAny::List(xs) => xs.read().write_json(w),
            RatAny::Tuple(xs) => xs.write_json(w),
            RatAny::Dict(d) => d.read().write_json(w),
            RatAny::Num(x) if rat_num_is_a(x, "float") => rat_num_number(x).unwrap_or(0.0).write_json(w),
            v => rat_raise("TypeError", format!("Object of type {} is not JSON serializable", v.type_name())),
        }
    }
    fn json_key(&self) -> String {
        match self {
            RatAny::None => "null".to_string(),
            RatAny::Bool(x) => x.json_key(),
            RatAny::Int(x) => x.json_key(),
            RatAny::Float(x) => x.json_key(),
            RatAny::Str(x) => x.json_key(),
            v => rat_raise("TypeError", format!("keys must be str, int, float, bool or None, not {}", v.type_name())),
        }
    }
}
