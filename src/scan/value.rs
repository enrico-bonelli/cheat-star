use anyhow::{Context, Result, ensure};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    I8,
    U8,
    I16,
    U16,
    #[default]
    I32,
    U32,
    I64,
    U64,
    F32,
    F64,
    Fixed64x100000,
    Fixed32x100000,
    Fixed32x1000,
    Utf8,
    Utf16,
}
impl Kind {
    pub const ALL: [Self; 15] = [
        Self::I8,
        Self::U8,
        Self::I16,
        Self::U16,
        Self::I32,
        Self::U32,
        Self::I64,
        Self::U64,
        Self::F32,
        Self::F64,
        Self::Fixed64x100000,
        Self::Fixed32x100000,
        Self::Fixed32x1000,
        Self::Utf8,
        Self::Utf16,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::I8 => "1 byte · signed",
            Self::U8 => "1 byte · unsigned",
            Self::I16 => "2 bytes · signed",
            Self::U16 => "2 bytes · unsigned",
            Self::I32 => "4 bytes · signed",
            Self::U32 => "4 bytes · unsigned",
            Self::I64 => "8 bytes · signed",
            Self::U64 => "8 bytes · unsigned",
            Self::F32 => "Float",
            Self::F64 => "Double",
            Self::Fixed64x100000 => "Fixed 64 · x100000",
            Self::Fixed32x100000 => "Fixed 32 · x100000",
            Self::Fixed32x1000 => "Fixed 32 · x1000",
            Self::Utf8 => "Text · UTF-8",
            Self::Utf16 => "Text · UTF-16LE",
        }
    }

    pub fn fixed_decimals(self) -> Option<usize> {
        match self {
            Self::Fixed64x100000 | Self::Fixed32x100000 => Some(5),
            Self::Fixed32x1000 => Some(3),
            _ => None,
        }
    }

    pub fn text(self) -> bool {
        matches!(self, Self::Utf8 | Self::Utf16)
    }

    pub(crate) fn is_integer(self) -> bool {
        matches!(
            self,
            Self::I8
                | Self::U8
                | Self::I16
                | Self::U16
                | Self::I32
                | Self::U32
                | Self::I64
                | Self::U64
        )
    }

    pub(crate) fn encode_hex(self, input: &str) -> Result<Vec<u8>> {
        ensure!(
            self.is_integer(),
            "Hexadecimal input requires an integer record"
        );
        let raw = input.trim();
        let hex = raw
            .strip_prefix("0x")
            .or_else(|| raw.strip_prefix("0X"))
            .or_else(|| raw.strip_prefix('$'))
            .unwrap_or(raw);
        ensure!(
            !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()),
            "Invalid hexadecimal value"
        );
        let n = u64::from_str_radix(hex, 16).context("Hexadecimal value exceeds record width")?;
        let width = self.width();
        ensure!(
            width == 8 || n < 1u64 << (width * 8),
            "Hexadecimal value exceeds record width"
        );
        Ok(n.to_le_bytes()[..width].to_vec())
    }

    pub fn width(self) -> usize {
        match self {
            Self::I8 | Self::U8 => 1,
            Self::I16 | Self::U16 => 2,
            Self::I32 | Self::U32 | Self::F32 | Self::Fixed32x100000 | Self::Fixed32x1000 => 4,
            Self::I64 | Self::U64 | Self::F64 | Self::Fixed64x100000 => 8,
            Self::Utf8 | Self::Utf16 => 0,
        }
    }

    pub(crate) fn encode(self, input: &str) -> Result<Vec<u8>> {
        macro_rules! number {
            ($t:ty) => {
                input
                    .trim()
                    .parse::<$t>()
                    .with_context(|| format!("Invalid value for {}", self.name()))?
                    .to_le_bytes()
                    .to_vec()
            };
        }
        let data = match self {
            Self::I8 => number!(i8),
            Self::U8 => number!(u8),
            Self::I16 => number!(i16),
            Self::U16 => number!(u16),
            Self::I32 => number!(i32),
            Self::U32 => number!(u32),
            Self::I64 => number!(i64),
            Self::U64 => number!(u64),
            Self::F32 => number!(f32),
            Self::F64 => number!(f64),
            Self::Fixed64x100000 | Self::Fixed32x100000 | Self::Fixed32x1000 => {
                let raw = parse_fixed(input, self.fixed_decimals().unwrap())?;
                if self.width() == 4 {
                    i32::try_from(raw)
                        .context("Fixed point value exceeds signed 32-bit range")?
                        .to_le_bytes()
                        .to_vec()
                } else {
                    raw.to_le_bytes().to_vec()
                }
            }
            Self::Utf8 => input.as_bytes().to_vec(),
            Self::Utf16 => input.encode_utf16().flat_map(u16::to_le_bytes).collect(),
        };
        ensure!(
            !data.is_empty() && data.len() <= 4096,
            "Enter between 1 and 4096 encoded bytes"
        );
        if self == Self::F32 {
            ensure!(
                f32::from_le_bytes(data[..].try_into()?).is_finite(),
                "Enter a finite float"
            );
        }
        if self == Self::F64 {
            ensure!(
                f64::from_le_bytes(data[..].try_into()?).is_finite(),
                "Enter a finite double"
            );
        }
        Ok(data)
    }

    pub(crate) fn format(self, bytes: &[u8]) -> String {
        self.format_as(bytes, DisplayMode::Standard)
    }

    pub(super) fn format_as(self, bytes: &[u8], mode: DisplayMode) -> String {
        if mode == DisplayMode::Hex && !self.text() {
            let mut raw = [0; 8];
            raw[..bytes.len()].copy_from_slice(bytes);
            return format!(
                "{:0width$X}",
                u64::from_le_bytes(raw),
                width = bytes.len() * 2
            );
        }
        macro_rules! number {
            ($t:ty) => {
                <$t>::from_le_bytes(bytes.try_into().unwrap()).to_string()
            };
        }
        match self {
            Self::I8 => number!(i8),
            Self::U8 => number!(u8),
            Self::I16 => number!(i16),
            Self::U16 => number!(u16),
            Self::I32 => number!(i32),
            Self::U32 => number!(u32),
            Self::I64 => number!(i64),
            Self::U64 => number!(u64),
            Self::F32 => number!(f32),
            Self::F64 => number!(f64),
            Self::Fixed64x100000 | Self::Fixed32x100000 | Self::Fixed32x1000 => {
                let raw = if self.width() == 4 {
                    i64::from(i32::from_le_bytes(bytes.try_into().unwrap()))
                } else {
                    i64::from_le_bytes(bytes.try_into().unwrap())
                };
                match mode {
                    DisplayMode::Standard => format_fixed(raw, self.fixed_decimals().unwrap()),
                    DisplayMode::Whole => {
                        (raw / 10i64.pow(self.fixed_decimals().unwrap() as u32)).to_string()
                    }
                    DisplayMode::Hex => unreachable!("hex handled above"),
                }
            }
            Self::Utf8 => String::from_utf8_lossy(bytes).into_owned(),
            Self::Utf16 => char::decode_utf16(
                bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .copied()
                    .map(u16::from_le_bytes),
            )
            .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect(),
        }
    }

    fn compare(self, a: &[u8], b: &[u8]) -> Option<std::cmp::Ordering> {
        macro_rules! cmp {
            ($t:ty) => {
                <$t>::from_le_bytes(a.try_into().unwrap())
                    .partial_cmp(&<$t>::from_le_bytes(b.try_into().unwrap()))
            };
        }
        match self {
            Self::I8 => cmp!(i8),
            Self::U8 => cmp!(u8),
            Self::I16 => cmp!(i16),
            Self::U16 => cmp!(u16),
            Self::I32 | Self::Fixed32x100000 | Self::Fixed32x1000 => cmp!(i32),
            Self::U32 => cmp!(u32),
            Self::I64 | Self::Fixed64x100000 => cmp!(i64),
            Self::U64 => cmp!(u64),
            Self::F32 => cmp!(f32),
            Self::F64 => cmp!(f64),
            Self::Utf8 | Self::Utf16 => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DisplayMode {
    Standard,
    Whole,
    Hex,
}

// Decimal input is exact even beyond the 53-bit precision of a double.
fn parse_fixed(input: &str, decimals: usize) -> Result<i64> {
    let input = input.trim();
    let unsigned = input.strip_prefix(['+', '-']).unwrap_or(input);
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    ensure!(
        (!whole.is_empty() || !fraction.is_empty())
            && whole
                .bytes()
                .chain(fraction.bytes())
                .all(|b| b.is_ascii_digit()),
        "Enter a decimal number using a dot"
    );
    ensure!(
        fraction.len() <= decimals,
        "Use at most {decimals} decimal places"
    );
    let digits = whole
        .bytes()
        .chain(fraction.bytes())
        .chain(std::iter::repeat_n(b'0', decimals - fraction.len()));
    // Accumulate negatives directly so i64::MIN has a valid representation.
    let sign = if input.starts_with('-') { -1 } else { 1 };
    let mut raw = 0i64;
    for digit in digits {
        raw = raw
            .checked_mul(10)
            .and_then(|v| v.checked_add(sign * i64::from(digit - b'0')))
            .context("Fixed point value exceeds signed 64-bit range")?;
    }
    Ok(raw)
}

fn format_fixed(raw: i64, decimals: usize) -> String {
    let magnitude = raw.unsigned_abs();
    let scale = 10u64.pow(decimals as u32);
    let whole = magnitude / scale;
    let fraction = magnitude % scale;
    let sign = if raw < 0 { "-" } else { "" };
    if fraction == 0 {
        return format!("{sign}{whole}");
    }
    let digits = format!("{fraction:0decimals$}");
    format!("{sign}{whole}.{}", digits.trim_end_matches('0'))
}

#[derive(Clone, Debug)]
pub struct Exact {
    pub(super) kind: Kind,
    pub(super) data: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Bounds {
    pub(super) kind: Kind,
    low: Vec<u8>,
    high: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct RoundedFloat {
    pub(super) kind: Kind,
    target: f64,
    scale: f64,
    low: f64,
    high: f64,
}

#[derive(Clone, Debug)]
pub enum Filter {
    Between(Bounds),
    Exact(Exact),
    Rounded(RoundedFloat),
    Unknown(Kind),
    Changed,
    Unchanged,
    Increased,
    Decreased,
}
impl Filter {
    pub fn exact(kind: Kind, input: &str) -> Result<Self> {
        Ok(Self::Exact(Exact {
            kind,
            data: kind.encode(input)?,
        }))
    }

    /// Cheat Engine default rounded float/double comparison: decimal precision
    /// is inferred from the input (`"100"` matches `[99.5, 100.5)`, `"100.3"`
    /// matches `[100.25, 100.35)`). Falls back to [`Filter::exact`] for
    /// non-floating types.
    pub fn rounded(kind: Kind, input: &str) -> Result<Self> {
        if !matches!(kind, Kind::F32 | Kind::F64) {
            return Self::exact(kind, input);
        }
        let raw = input.trim();
        let target: f64 = match kind {
            Kind::F32 => f64::from(
                raw.parse::<f32>()
                    .with_context(|| format!("Invalid value for {}", kind.name()))?,
            ),
            Kind::F64 => raw
                .parse::<f64>()
                .with_context(|| format!("Invalid value for {}", kind.name()))?,
            _ => unreachable!(),
        };
        ensure!(target.is_finite(), "Enter a finite float");
        let max_decimals = if kind == Kind::F32 { 7 } else { 15 };
        // Ignore scientific notation for decimal counting (use exact match instead).
        if raw.contains(['e', 'E']) {
            return Self::exact(kind, input);
        }
        let decimals = raw
            .split_once('.')
            .map_or(0, |(_, frac)| frac.len().min(max_decimals));
        let scale = 10f64.powi(decimals as i32);
        let rounded_target = (target * scale).round() / scale;
        let half = 0.5 / scale;
        Ok(Self::Rounded(RoundedFloat {
            kind,
            target: rounded_target,
            scale,
            low: rounded_target - half - half * 1e-6,
            high: rounded_target + half + half * 1e-6,
        }))
    }

    /// Inclusive numeric interval. Compare in the original storage type so a
    /// 64-bit integer or fixed-point boundary never passes through a float.
    pub fn between(kind: Kind, low: &str, high: &str) -> Result<Self> {
        ensure!(!kind.text(), "Between requires a numeric type");
        let low = kind.encode(low).context("Invalid minimum")?;
        let high = kind.encode(high).context("Invalid maximum")?;
        ensure!(
            kind.compare(&low, &high).is_some_and(|o| o.is_le()),
            "Minimum exceeds maximum"
        );
        Ok(Self::Between(Bounds { kind, low, high }))
    }

    /// Only unique encodings can use the byte prefilter and share the search
    /// word as their previous sample. Both signs of floating zero compare equal.
    pub(super) fn exact_pattern(&self) -> Option<&[u8]> {
        let Self::Exact(e) = self else { return None };
        if matches!(e.kind, Kind::F32 | Kind::F64)
            && e.kind
                .compare(&e.data, &[0; 8][..e.data.len()])
                .is_some_and(|o| o.is_eq())
        {
            return None;
        }
        Some(&e.data)
    }

    pub(super) fn accepts(&self, kind: Kind, old: &[u8], now: &[u8]) -> bool {
        match self {
            Self::Between(b) => {
                kind.compare(&b.low, now).is_some_and(|o| o.is_le())
                    && kind.compare(now, &b.high).is_some_and(|o| o.is_le())
            }
            Self::Exact(e) if matches!(kind, Kind::F32 | Kind::F64) => {
                kind.compare(now, &e.data).is_some_and(|o| o.is_eq())
            }
            Self::Exact(e) => now == e.data,
            Self::Rounded(r) => {
                let v = match kind {
                    Kind::F32 => f64::from(f32::from_le_bytes(now.try_into().unwrap())),
                    Kind::F64 => f64::from_le_bytes(now.try_into().unwrap()),
                    _ => return false,
                };
                if !v.is_finite() || v < r.low || v > r.high {
                    return false;
                }
                (v * r.scale).round() / r.scale == r.target
            }
            Self::Changed => old != now,
            Self::Unchanged => old == now,
            Self::Increased => kind.compare(old, now).is_some_and(|o| o.is_lt()),
            Self::Decreased => kind.compare(old, now).is_some_and(|o| o.is_gt()),
            Self::Unknown(_) => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Sample {
    Small([u8; 8]),
    Long(Arc<[u8]>),
}
impl Sample {
    pub fn new(bytes: &[u8]) -> Self {
        if bytes.len() > 8 {
            return Self::Long(Arc::from(bytes));
        }
        let mut data = [0; 8];
        data[..bytes.len()].copy_from_slice(bytes);
        Self::Small(data)
    }
    pub fn bytes(&self, n: usize) -> &[u8] {
        match self {
            Self::Small(b) => &b[..n],
            Self::Long(b) => b,
        }
    }
}
