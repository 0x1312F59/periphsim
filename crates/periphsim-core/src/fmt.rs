//! A small subset of Rust's format spec, used by `{field:spec}` placeholders:
//! `[<|>][+][0][width][.precision][d|f|x|X|b|s]`, e.g. `+08.2`, `04X`, `>10`, `.3`.

use crate::Error;
use crate::value::Value;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spec {
    pub left: bool,
    pub sign: bool,
    pub zero: bool,
    pub width: usize,
    pub precision: Option<usize>,
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Kind {
    #[default]
    Auto,
    Int,
    Float,
    HexLower,
    HexUpper,
    Bin,
    Str,
}

impl Spec {
    pub fn parse(s: &str) -> Result<Spec, Error> {
        let bad = || Error::new(format!("invalid format spec `{s}` (expected e.g. `+08.2`, `04X`, `>10`)"));
        let mut spec = Spec::default();
        let mut rest = s;
        if let Some(r) = rest.strip_prefix('<') {
            spec.left = true;
            rest = r;
        } else if let Some(r) = rest.strip_prefix('>') {
            rest = r;
        }
        if let Some(r) = rest.strip_prefix('+') {
            spec.sign = true;
            rest = r;
        }
        if let Some(r) = rest.strip_prefix('0') {
            spec.zero = true;
            rest = r;
        }
        let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 {
            spec.width = rest[..digits].parse().map_err(|_| bad())?;
            rest = &rest[digits..];
        }
        if let Some(r) = rest.strip_prefix('.') {
            let digits = r.chars().take_while(|c| c.is_ascii_digit()).count();
            if digits == 0 {
                return Err(bad());
            }
            spec.precision = Some(r[..digits].parse().map_err(|_| bad())?);
            rest = &r[digits..];
        }
        spec.kind = match rest {
            "" => Kind::Auto,
            "d" => Kind::Int,
            "f" => Kind::Float,
            "x" => Kind::HexLower,
            "X" => Kind::HexUpper,
            "b" => Kind::Bin,
            "s" => Kind::Str,
            _ => return Err(bad()),
        };
        Ok(spec)
    }

    pub fn format(&self, v: &Value) -> Result<String, Error> {
        let not_num = || Error::new(format!("value `{v}` is not a number"));
        let body = match self.kind {
            Kind::Str => return Ok(self.pad(v.to_string())),
            Kind::HexLower | Kind::HexUpper | Kind::Bin => {
                let n = v.as_i64().ok_or_else(not_num)?;
                let s = match self.kind {
                    Kind::HexLower => format!("{n:x}"),
                    Kind::HexUpper => format!("{n:X}"),
                    _ => format!("{n:b}"),
                };
                return Ok(self.pad_number(s));
            }
            Kind::Int => {
                let n = v.as_i64().ok_or_else(not_num)?;
                self.signed(n.to_string(), n < 0)
            }
            Kind::Float => {
                let x = v.as_f64().ok_or_else(not_num)?;
                self.signed(format!("{:.*}", self.precision.unwrap_or(6), x.abs()), x < 0.0)
            }
            Kind::Auto => match (v, self.precision) {
                (Value::Str(s), None) if s.trim().parse::<f64>().is_err() || !(self.sign || self.zero) => {
                    return Ok(self.pad(s.clone()));
                }
                (Value::Bool(_), _) => return Ok(self.pad(v.to_string())),
                (_, Some(p)) => {
                    let x = v.as_f64().ok_or_else(not_num)?;
                    self.signed(format!("{:.*}", p, x.abs()), x < 0.0)
                }
                (Value::Int(n), None) => self.signed(n.unsigned_abs().to_string(), *n < 0),
                _ => {
                    let x = v.as_f64().ok_or_else(not_num)?;
                    self.signed(crate::value::trim_float(x.abs()), x < 0.0)
                }
            },
        };
        Ok(body)
    }

    fn signed(&self, digits: String, negative: bool) -> String {
        let digits = digits.trim_start_matches('-').to_string();
        let sign = if negative {
            "-"
        } else if self.sign {
            "+"
        } else {
            ""
        };
        if self.zero && !self.left {
            let fill = self.width.saturating_sub(sign.len() + digits.len());
            format!("{sign}{}{digits}", "0".repeat(fill))
        } else {
            self.pad(format!("{sign}{digits}"))
        }
    }

    fn pad_number(&self, s: String) -> String {
        if self.zero && !self.left && s.len() < self.width {
            format!("{}{s}", "0".repeat(self.width - s.len()))
        } else {
            self.pad(s)
        }
    }

    fn pad(&self, s: String) -> String {
        let len = s.chars().count();
        if len >= self.width {
            return s;
        }
        let fill = " ".repeat(self.width - len);
        if self.left { format!("{s}{fill}") } else { format!("{fill}{s}") }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(spec: &str, v: Value) -> String {
        Spec::parse(spec).unwrap().format(&v).unwrap()
    }

    #[test]
    fn numbers() {
        assert_eq!(f("+08.2", Value::Float(12.5)), "+0012.50");
        assert_eq!(f("+08.2", Value::Float(-3.0)), "-0003.00");
        assert_eq!(f("08.1", Value::Int(7)), "000007.0");
        assert_eq!(f("05", Value::Int(42)), "00042");
        assert_eq!(f("+", Value::Int(42)), "+42");
        assert_eq!(f("", Value::Float(1.25)), "1.25");
        assert_eq!(f("04X", Value::Int(255)), "00FF");
        assert_eq!(f("x", Value::Str("0x1f".into())), "1f");
        assert_eq!(f("d", Value::Float(2.6)), "3");
        assert_eq!(f(".1", Value::Str("2.25".into())), "2.2");
    }

    #[test]
    fn strings() {
        assert_eq!(f(">6", Value::Str("ab".into())), "    ab");
        assert_eq!(f("<6", Value::Str("ab".into())), "ab    ");
        assert_eq!(f("", Value::Str("ST".into())), "ST");
        assert_eq!(f("05", Value::Str("12".into())), "00012");
    }

    #[test]
    fn rejects_garbage() {
        assert!(Spec::parse("abc").is_err());
        assert!(Spec::parse("5.").is_err());
    }
}
