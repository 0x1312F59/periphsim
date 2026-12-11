//! Field generators.

use indexmap::IndexMap;
use rand::RngExt;
use rand::rngs::StdRng;

use crate::Error;
use crate::profile::{ColumnRef, FieldSpec, Order, Profile};
use crate::value::Value;

/// Values of the frame being rendered, in field order (plus extras such as `weight_stable`).
pub type Ctx = IndexMap<String, Value>;

pub struct FieldGen {
    pub name: String,
    kind: Kind,
}

enum Kind {
    Const(Value),
    List { values: Vec<Value>, order: Order, idx: usize },
    Range { min: f64, max: f64, decimals: u32 },
    Counter { start: i64, step: i64, max: Option<i64>, next: i64 },
    Hex { bytes: usize, prefix: String },
    Ean13 { prefix: String },
    Walk(Walk),
    Pick { when: String, negate: bool, then: Value, otherwise: Value },
    Time { format: String },
}

impl FieldGen {
    pub fn new(name: &str, spec: &FieldSpec, profile: &Profile) -> Result<FieldGen, Error> {
        let err = |m: String| Error::new(format!("fields.{name}: {m}"));
        let value = |v: &toml::Value| Value::from_toml(v).ok_or_else(|| err(format!("unsupported value {v}")));
        let kind = match spec {
            FieldSpec::Const { value: v } => Kind::Const(value(v)?),
            FieldSpec::List { values, order } => {
                if values.is_empty() {
                    return Err(err("`values` is empty".into()));
                }
                let values = values.iter().map(value).collect::<Result<_, _>>()?;
                Kind::List { values, order: *order, idx: 0 }
            }
            FieldSpec::Range { min, max, decimals } => {
                if min > max {
                    return Err(err("min > max".into()));
                }
                Kind::Range { min: *min, max: *max, decimals: *decimals }
            }
            FieldSpec::Counter { start, step, max } => {
                Kind::Counter { start: *start, step: *step, max: *max, next: *start }
            }
            FieldSpec::Hex { bytes, prefix } => {
                if *bytes == 0 {
                    return Err(err("`bytes` must be > 0".into()));
                }
                Kind::Hex { bytes: *bytes, prefix: prefix.clone() }
            }
            FieldSpec::Ean13 { prefix } => {
                if prefix.len() > 12 || !prefix.chars().all(|c| c.is_ascii_digit()) {
                    return Err(err("prefix must be at most 12 digits".into()));
                }
                Kind::Ean13 { prefix: prefix.clone() }
            }
            FieldSpec::Walk { rest, min, max, rate, noise, resolution, hold, idle } => {
                if min > max || *resolution <= 0.0 || !(0.0..=1.0).contains(rate) || *rate == 0.0 {
                    return Err(err("need min <= max, resolution > 0 and 0 < rate <= 1".into()));
                }
                Kind::Walk(Walk {
                    rest: *rest,
                    min: *min,
                    max: *max,
                    rate: *rate,
                    noise: *noise,
                    resolution: *resolution,
                    hold: *hold,
                    idle: *idle,
                    value: *rest,
                    phase: Phase::Idle(*idle),
                })
            }
            FieldSpec::Pick { when, then, otherwise } => {
                let (negate, when) = match when.strip_prefix('!') {
                    Some(w) => (true, w.trim().to_string()),
                    None => (false, when.trim().to_string()),
                };
                Kind::Pick { when, negate, then: value(then)?, otherwise: value(otherwise)? }
            }
            FieldSpec::Time { format } => {
                use std::fmt::Write;
                let mut probe = String::new();
                if write!(probe, "{}", chrono::Local::now().format(format)).is_err() {
                    return Err(err(format!("invalid time format `{format}`")));
                }
                Kind::Time { format: format.clone() }
            }
            FieldSpec::Csv { path, column, order } => {
                let full = profile.resolve_path(path);
                let text = std::fs::read_to_string(&full).map_err(|e| err(format!("{}: {e}", full.display())))?;
                let values = read_csv_column(&text, column).map_err(err)?;
                Kind::List { values: values.into_iter().map(Value::Str).collect(), order: *order, idx: 0 }
            }
        };
        Ok(FieldGen { name: name.to_string(), kind })
    }

    /// Names this generator publishes besides its own (checked by templates and `pick`).
    pub fn extras(&self) -> Vec<String> {
        match self.kind {
            Kind::Walk(_) => vec![format!("{}_stable", self.name)],
            _ => vec![],
        }
    }

    pub fn depends_on(&self) -> Option<&str> {
        match &self.kind {
            Kind::Pick { when, .. } => Some(when),
            _ => None,
        }
    }

    pub fn step(&mut self, rng: &mut StdRng, ctx: &mut Ctx) {
        let v = match &mut self.kind {
            Kind::Const(v) => v.clone(),
            Kind::List { values, order, idx } => match order {
                Order::Sequence => {
                    let v = values[*idx % values.len()].clone();
                    *idx = (*idx + 1) % values.len();
                    v
                }
                Order::Random => values[rng.random_range(0..values.len())].clone(),
            },
            Kind::Range { min, max, decimals } => {
                let x = if min == max { *min } else { rng.random_range(*min..=*max) };
                if *decimals == 0 {
                    Value::Int(x.round() as i64)
                } else {
                    let p = 10f64.powi(*decimals as i32);
                    Value::Float((x * p).round() / p)
                }
            }
            Kind::Counter { start, step, max, next } => {
                let v = *next;
                *next = next.wrapping_add(*step);
                if let Some(m) = max
                    && ((*step > 0 && *next > *m) || (*step < 0 && *next < *m))
                {
                    *next = *start;
                }
                Value::Int(v)
            }
            Kind::Hex { bytes, prefix } => {
                let mut s = prefix.clone();
                for _ in 0..*bytes {
                    s.push_str(&format!("{:02X}", rng.random::<u8>()));
                }
                Value::Str(s)
            }
            Kind::Ean13 { prefix } => {
                let mut digits: Vec<u8> = prefix.bytes().map(|b| b - b'0').collect();
                while digits.len() < 12 {
                    digits.push(rng.random_range(0..10));
                }
                digits.push(ean13_check(&digits));
                Value::Str(digits.iter().map(|d| (b'0' + d) as char).collect())
            }
            Kind::Walk(w) => {
                let stable = w.step(rng);
                ctx.insert(format!("{}_stable", self.name), Value::Bool(stable));
                Value::Float(w.value)
            }
            Kind::Pick { when, negate, then, otherwise } => {
                let cond = ctx.get(when.as_str()).map(Value::truthy).unwrap_or(false) != *negate;
                if cond { then.clone() } else { otherwise.clone() }
            }
            Kind::Time { format } => Value::Str(chrono::Local::now().format(format).to_string()),
        };
        ctx.insert(self.name.clone(), v);
    }
}

pub fn ean13_check(first12: &[u8]) -> u8 {
    let sum: u32 = first12.iter().enumerate().map(|(i, d)| *d as u32 * if i % 2 == 0 { 1 } else { 3 }).sum();
    ((10 - sum % 10) % 10) as u8
}

fn read_csv_column(text: &str, column: &ColumnRef) -> Result<Vec<String>, String> {
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let header = lines.next().ok_or("CSV file is empty")?;
    let delim = if header.contains(';') && !header.contains(',') { ';' } else { ',' };
    let split = |l: &str| l.split(delim).map(|c| c.trim().trim_matches('"').to_string()).collect::<Vec<_>>();
    let idx = match column {
        ColumnRef::Index(i) => *i,
        ColumnRef::Name(n) => {
            split(header).iter().position(|h| h == n).ok_or_else(|| format!("no column `{n}` in CSV header"))?
        }
    };
    let values: Vec<String> = lines.filter_map(|l| split(l).get(idx).cloned()).collect();
    if values.is_empty() {
        return Err("CSV column has no values".into());
    }
    Ok(values)
}

struct Walk {
    rest: f64,
    min: f64,
    max: f64,
    rate: f64,
    noise: f64,
    resolution: f64,
    hold: u32,
    idle: u32,
    value: f64,
    phase: Phase,
}

#[derive(Clone, Copy)]
enum Phase {
    Idle(u32),
    Loading(f64),
    Holding(u32),
    Unloading,
}

impl Walk {
    fn round(&self, x: f64) -> f64 {
        (x / self.resolution).round() * self.resolution
    }

    /// Advances one frame, returns whether the reading is stable.
    fn step(&mut self, rng: &mut StdRng) -> bool {
        match self.phase {
            Phase::Idle(n) => {
                self.value = self.round(self.rest);
                if n == 0 {
                    let target = if self.min == self.max { self.min } else { rng.random_range(self.min..=self.max) };
                    self.phase = Phase::Loading(self.round(target));
                } else {
                    self.phase = Phase::Idle(n - 1);
                }
                true
            }
            Phase::Loading(target) => {
                if self.approach(target, rng) {
                    self.phase = Phase::Holding(self.hold);
                    true
                } else {
                    false
                }
            }
            Phase::Holding(n) => {
                self.phase = if n == 0 { Phase::Unloading } else { Phase::Holding(n - 1) };
                true
            }
            Phase::Unloading => {
                if self.approach(self.rest, rng) {
                    self.phase = Phase::Idle(self.idle);
                    true
                } else {
                    false
                }
            }
        }
    }

    fn approach(&mut self, target: f64, rng: &mut StdRng) -> bool {
        let diff = target - self.value;
        if diff.abs() <= self.resolution * 1.5 {
            self.value = target;
            return true;
        }
        let jitter = if self.noise > 0.0 { rng.random_range(-self.noise..=self.noise) } else { 0.0 };
        self.value = self.round(self.value + diff * self.rate + jitter);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ean13_check_digit() {
        // 4006381333931 is a well known valid EAN-13.
        assert_eq!(ean13_check(&[4, 0, 0, 6, 3, 8, 1, 3, 3, 3, 9, 3]), 1);
    }

    #[test]
    fn csv_column() {
        let csv = "id,epc\n1,E200AA\n2,E200BB\n";
        assert_eq!(read_csv_column(csv, &ColumnRef::Name("epc".into())).unwrap(), vec!["E200AA", "E200BB"]);
        assert_eq!(read_csv_column(csv, &ColumnRef::Index(0)).unwrap(), vec!["1", "2"]);
        assert!(read_csv_column(csv, &ColumnRef::Name("nope".into())).is_err());
    }
}
