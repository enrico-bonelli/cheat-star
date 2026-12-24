//! CE's numeric scan options for little-endian Single and Double values.
use super::{Kind, Request};
use anyhow::{Result, bail, ensure};

#[derive(Clone, Copy)]
struct Precision {
    single: bool,
    unit: f64,
}

impl Precision {
    fn cast(self, n: f64) -> f64 {
        if self.single { (n as f32) as f64 } else { n }
    }

    // Match Free Pascal's RoundTo overloads: divide by the decimal unit,
    // round halfway cases to even and scale back, all at the target width.
    fn round(self, n: f64) -> f64 {
        if self.single {
            let unit = self.unit as f32;
            let scaled = (n as f32) / unit;
            if scaled.is_finite() {
                (scaled.round_ties_even() * unit) as f64
            } else {
                n
            }
        } else {
            let scaled = n / self.unit;
            if scaled.is_finite() {
                scaled.round_ties_even() * self.unit
            } else {
                n
            }
        }
    }

    fn input(self, text: &str) -> Result<f64> {
        let mut value = self.cast(text.parse()?);
        if self.unit != 1.0 {
            value = self.round(value)
        }
        ensure!(
            value.is_finite(),
            "Expected a finite scan value at the selected precision"
        );
        Ok(value)
    }

    fn read(self, bytes: &[u8]) -> f64 {
        if self.single {
            f32::from_le_bytes(bytes.try_into().unwrap()) as f64
        } else {
            f64::from_le_bytes(bytes.try_into().unwrap())
        }
    }
}

enum Comparison {
    Any,
    Rounded(f64),
    Extreme(f64, f64),
    Truncated(f64, f64),
    Between(f64, f64),
    Greater(f64),
    Smaller(f64),
    Increased,
    Decreased,
    Changed(bool),
    Delta(f64),
}

pub(super) struct FloatTest {
    precision: Precision,
    comparison: Comparison,
}

impl FloatTest {
    pub(super) fn compile(r: &Request, kind: Kind, refining: bool) -> Result<Self> {
        use Comparison::*;
        ensure!(r.rounding <= 2, "Invalid floating-point rounding mode");
        let low = r.low.trim().replace(',', ".");
        let uses_input = matches!(r.option, 1..=4 | 6 | 8);
        ensure!(
            !uses_input || !r.hex,
            "Floating-point scans require decimal input"
        );
        let digits = if !uses_input || low.contains(['e', 'E']) {
            0
        } else {
            low.split_once('.').map_or(0, |(_, tail)| tail.len())
        };
        ensure!(digits <= 37, "At most 37 fractional digits are supported");
        let p = Precision {
            single: kind == Kind::F32,
            unit: format!("1e-{digits}").parse()?,
        };
        let comparison = match r.option {
            0 if !refining => Any,
            1 => {
                let target = p.input(&low)?;
                match r.rounding {
                    0 => Rounded(target),
                    1 => Extreme(p.cast(target - p.unit), p.cast(target + p.unit)),
                    _ => Truncated(target, p.cast(target + p.unit)),
                }
            }
            2 => {
                let a = p.input(&low)?;
                let b = p.input(&r.high.trim().replace(',', "."))?;
                ensure!(a <= b, "Minimum exceeds maximum");
                Between(a, b)
            }
            3 => Greater(p.input(&low)?),
            4 => Smaller(p.input(&low)?),
            5 if refining => Increased,
            7 if refining => Decreased,
            6 | 8 if refining => {
                // The CE delta operand is a Single even for a Double scan.
                let delta = Precision { single: true, ..p }.input(&low)?;
                Delta(if r.option == 6 { delta } else { -delta })
            }
            9 | 10 if refining => Changed(r.option == 9),
            _ => bail!("Unsupported floating-point scan option"),
        };
        Ok(Self {
            precision: p,
            comparison,
        })
    }

    pub(super) fn accepts(&self, bytes: &[u8], previous: &[u8]) -> bool {
        use Comparison::*;
        let p = self.precision;
        let now = p.read(bytes);
        let old = || p.read(previous);
        match self.comparison {
            Any => true,
            Rounded(value) => p.round(now) == value,
            Extreme(low, high) if !p.single => low < now && now < high,
            Extreme(low, high) | Between(low, high) => low <= now && now <= high,
            Truncated(low, high) => low <= now && now < high,
            Greater(value) => now > value,
            Smaller(value) => now < value,
            Increased => now > old(),
            Decreased => now < old(),
            Changed(wanted) => (now != old()) == wanted,
            Delta(d) => bytes != previous && p.round(now) == p.round(p.cast(old() + d)),
        }
    }
}
