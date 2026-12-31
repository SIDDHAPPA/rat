//! Format specs: what stands after the `:` in `f"{x:>10,.2f}"`.

use crate::types::{big_ints, Type};

/// `[[fill]align][sign][#][0][width][,|_][.precision][kind]`, as in Python.
#[derive(Clone, Debug, PartialEq)]
pub struct FormatSpec {
    pub fill: char,
    /// `<`, `>`, `^` or `=` (between the sign and the digits).
    pub align: Option<char>,
    /// `-`, `+` or a space.
    pub sign: Option<char>,
    /// Write `0x`, `0o` or `0b` in front?
    pub prefix: bool,
    pub width: usize,
    pub group: Option<char>,
    pub precision: Option<usize>,
    pub kind: Option<char>,
}

/// The largest width and precision, so that a typo can't use up all memory.
const MAX_SIZE: usize = 10_000;

fn number(chars: &mut std::iter::Peekable<std::str::Chars>) -> Option<usize> {
    let mut n: Option<usize> = None;
    while let Some(d) = chars.peek().and_then(|c| c.to_digit(10)) {
        chars.next();
        n = Some(n.unwrap_or(0).saturating_mul(10).saturating_add(d as usize));
    }
    n
}

impl FormatSpec {
    pub fn parse(spec: &str) -> Option<FormatSpec> {
        let is_align = |c: &char| matches!(c, '<' | '>' | '^' | '=');
        let mut fill = None;
        let mut align = None;
        let mut chars = spec.chars().peekable();
        if spec.chars().nth(1).filter(is_align).is_some() {
            fill = chars.next();
            align = chars.next();
        } else if chars.peek().is_some_and(is_align) {
            align = chars.next();
        }
        let sign = chars.next_if(|c| matches!(c, '+' | '-' | ' '));
        let prefix = chars.next_if_eq(&'#').is_some();
        if chars.next_if_eq(&'0').is_some() {
            fill = fill.or(Some('0'));
            align = align.or(Some('0'));
        }
        let width = number(&mut chars).unwrap_or(0);
        let group = chars.next_if(|c| matches!(c, ',' | '_'));
        let precision = match chars.next_if_eq(&'.') {
            Some(_) => Some(number(&mut chars)?),
            None => None,
        };
        let kind = chars.next();
        if chars.next().is_some() || width > MAX_SIZE || precision.unwrap_or(0) > MAX_SIZE {
            return None;
        }
        let fill = fill.unwrap_or(' ');
        Some(FormatSpec { fill, align, sign, prefix, width, group, precision, kind })
    }

    /// The code that a value of type `ty` is formatted with, or what is wrong.
    pub fn resolve(mut self, ty: &Type) -> Result<FormatSpec, String> {
        let is_whole = matches!(ty, Type::Int | Type::Bool);
        let is_number = is_whole || *ty == Type::Float;
        // `05` puts the zeros after the sign of a number, but at the end of a text.
        if self.align == Some('0') {
            self.align = is_number.then_some('=');
        }
        let fits = match self.kind {
            None => true,
            Some('d' | 'b' | 'o' | 'x' | 'X' | 'c') => is_whole,
            Some('n' | 'e' | 'E' | 'f' | 'F' | 'g' | 'G' | '%') => is_number,
            Some('s') => *ty == Type::Str,
            Some(_) => return Err("unsupported format spec `{}`".to_string()),
        };
        if *ty == Type::Unknown {
            return Ok(self);
        }
        if !fits {
            let what = match self.kind {
                Some('s') => "a `str`",
                Some('d' | 'b' | 'o' | 'x' | 'X' | 'c') => "an `int`",
                _ => "a number",
            };
            return Err(format!("format spec `{{}}` requires {}, not `{}`", what, ty.display()));
        }
        let for_numbers = self.sign.is_some() || self.group.is_some() || self.align == Some('=');
        if !is_number && (for_numbers || self.prefix) {
            return Err(format!("format spec `{{}}` requires a number, not `{}`", ty.display()));
        }
        if !is_number && *ty != Type::Str {
            if self.precision.is_some() {
                return Err(format!("format spec `{{}}` requires a number, not `{}`", ty.display()));
            }
            if self.width > 0 && self.align.is_none() {
                let ty = ty.display();
                return Err(format!("format spec `{{}}` needs `<`, `>` or `^` for `{}`", ty));
            }
        }
        let as_int = is_whole && matches!(self.kind, None | Some('d' | 'b' | 'o' | 'x' | 'X' | 'c' | 'n'));
        let based = matches!(self.kind, Some('b' | 'o' | 'x' | 'X'));
        let is_char = self.kind == Some('c');
        let is_bad = as_int && self.precision.is_some()
            || based && self.group == Some(',')
            || self.kind == Some('n') && self.group.is_some()
            || is_char && (self.sign.is_some() || self.group.is_some() || self.prefix);
        if is_bad {
            return Err("these parts of the format spec `{}` can't be used together".to_string());
        }
        if self.align.is_none() {
            self.align = Some(if is_number { '>' } else { '<' });
        }
        Ok(self)
    }

    /// Emits the text of the value behind the reference `r` of type `ty`.
    pub fn emit(self, r: &str, ty: &Type) -> String {
        let is_plain = self.width == 0 && self.sign.is_none() && self.group.is_none() && !self.prefix;
        if let (Some('f'), Some(digits), Type::Int | Type::Float, true) =
            (self.kind, self.precision, ty, is_plain)
        {
            return format!("rat_fixed((*({})) as f64, {})", r, digits);
        }
        let is_float = *ty == Type::Float || matches!(self.kind, Some('e' | 'E' | 'f' | 'F' | 'g' | 'G' | '%'));
        let (function, value) = match ty {
            Type::Int if !is_float && big_ints() => ("rat_format_int", format!("&*({})", r)),
            Type::Int if !is_float => ("rat_format_int", format!("*({})", r)),
            Type::Bool if !is_float => ("rat_format_int", format!("(*({})) as i64", r)),
            Type::Bool => ("rat_format_float", format!("(*({})) as i64 as f64", r)),
            Type::Int | Type::Float => ("rat_format_float", format!("(*({})) as f64", r)),
            _ => ("rat_format_text", format!("({}).rat_str()", r)),
        };
        format!(
            "{}({}, &RatFormat {{ fill: {:?}, align: {:?}, sign: {:?}, prefix: {}, width: {}, group: {:?}, precision: {:?}, kind: {:?} }})",
            function,
            value,
            self.fill,
            self.align.unwrap_or('<'),
            self.sign.unwrap_or('-'),
            self.prefix,
            self.width,
            self.group,
            self.precision,
            self.kind.unwrap_or(' '),
        )
    }
}

/// Checks the format spec `spec` of a value of type `ty`.
pub fn check(spec: &str, ty: &Type) -> Result<(), String> {
    if spec.is_empty() {
        return Ok(());
    }
    FormatSpec::parse(spec)
        .ok_or_else(|| "unsupported format spec `{}`".to_string())
        .and_then(|f| f.resolve(ty))
        .map(|_| ())
        .map_err(|message| message.replacen("{}", spec, 1))
}
