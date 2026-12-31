mod relative_time;
#[cfg(test)]
mod tests;

use std::fmt::{self, Display, Formatter, Write as _};

pub(crate) use relative_time::RelativeTime;

pub(crate) const MIB: u64 = 1 << 20;
pub(crate) const MAX_DECIMALS: u8 = 2;
pub(crate) const MISSING: &str = "—";

const SUFFIXES: [(u8, &str); 4] = [(3, "k"), (6, "M"), (9, "B"), (12, "T")];
const BINARY_UNITS: [&str; 6] = ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];

pub(crate) struct Count(pub(crate) u64);

impl Display for Count {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let digits = self.0.to_string();
        for (index, digit) in digits.chars().enumerate() {
            if index > 0 && (digits.len() - index).is_multiple_of(3) {
                f.write_char(',')?;
            }
            f.write_char(digit)?;
        }
        Ok(())
    }
}

pub(crate) struct ScaledCount {
    pub(crate) value: i64,
    pub(crate) scale: u32,
    pub(crate) step: u32,
}

impl Display for ScaledCount {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let step = u64::from(self.step);
        let rounded = round_div(self.value.unsigned_abs(), step);
        if self.value < 0 && rounded != 0 {
            f.write_char('-')?;
        }
        let scale = (u64::from(self.scale) / step).max(1);
        Count(rounded / scale).fmt(f)?;
        write_fraction(f, rounded % scale, scale.ilog10())
    }
}

pub(crate) struct Compact {
    pub(crate) value: i64,
    pub(crate) decimals: u8,
}

impl Display for Compact {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let magnitude = self.value.unsigned_abs();
        if self.value < 0 {
            f.write_char('-')?;
        }
        if magnitude < 1_000 {
            return write!(f, "{magnitude}");
        }
        let mut suffixes = SUFFIXES.iter().peekable();
        while let Some(&(power, suffix)) = suffixes.next() {
            let decimals = self.decimals.min(MAX_DECIMALS);
            let step = 10_u64.pow(u32::from(power - decimals));
            let rounded = round_div(magnitude, step);
            let scale = 10_u64.pow(u32::from(decimals));
            if rounded / scale < 1_000 || suffixes.peek().is_none() {
                write!(f, "{}", rounded / scale)?;
                write_fraction(f, rounded % scale, u32::from(decimals))?;
                return f.write_str(suffix);
            }
        }
        Ok(())
    }
}

pub(crate) struct Bytes {
    pub(crate) size_bytes: u64,
    pub(crate) decimals: u8,
}

impl Display for Bytes {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        if self.size_bytes < 1_024 {
            return write!(f, "{} B", self.size_bytes);
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "a size is shown to a few significant digits"
        )]
        let mut size = self.size_bytes as f64;
        let decimals = self.decimals.min(MAX_DECIMALS);
        for (index, unit) in BINARY_UNITS.iter().enumerate() {
            size /= 1_024.;
            let rounded = rounded(size, decimals);
            if rounded < 1_024. || index + 1 == BINARY_UNITS.len() {
                return write!(f, "{rounded:.*} {unit}", usize::from(decimals));
            }
        }
        Ok(())
    }
}

pub(crate) struct Percent {
    pub(crate) percent: f64,
    pub(crate) decimals: u8,
}

impl Display for Percent {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        fixed(f, self.percent, self.decimals, "%")
    }
}

pub(crate) struct Distance(pub(crate) f64);

impl Display for Distance {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        const METERS_PER_KILOMETER: f64 = 1_000.;
        let (value, unit) = if self.0.abs() >= METERS_PER_KILOMETER {
            (self.0 / METERS_PER_KILOMETER, "km")
        } else {
            (self.0, "m")
        };
        let amount = Decimal {
            value,
            decimals: MAX_DECIMALS,
        };
        write!(f, "{amount} {unit}")
    }
}

pub(crate) struct Clock(pub(crate) u64);

impl Display for Clock {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{:02}", self.0 / 60, self.0 % 60)
    }
}

pub(crate) struct Seconds(pub(crate) u64);

impl Display for Seconds {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{} s", self.0)
    }
}

pub(crate) struct Milliseconds(pub(crate) f64);

impl Display for Milliseconds {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        fixed(f, self.0, 1, " ms")
    }
}

pub(crate) struct Hertz(pub(crate) f64);

impl Display for Hertz {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        fixed(f, self.0, 2, " Hz")
    }
}

pub(crate) struct FramesPerSecond(pub(crate) f64);

impl Display for FramesPerSecond {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        fixed(f, self.0, 1, " FPS")
    }
}

pub(crate) struct Decimal {
    pub(crate) value: f64,
    pub(crate) decimals: u8,
}

impl Display for Decimal {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        if !self.value.is_finite() {
            return f.write_str(MISSING);
        }
        let decimals = self.decimals.min(MAX_DECIMALS);
        let text = format!(
            "{:.*}",
            usize::from(decimals),
            rounded(self.value, decimals)
        );
        if text.contains('.') {
            f.write_str(text.trim_end_matches('0').trim_end_matches('.'))
        } else {
            f.write_str(&text)
        }
    }
}

pub(crate) struct OrMissing<T>(pub(crate) Option<T>);

impl<T: Display> Display for OrMissing<T> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Some(value) => value.fmt(f),
            None => f.write_str(MISSING),
        }
    }
}

pub(crate) const fn memory_size(size_bytes: u64) -> Bytes {
    Bytes {
        size_bytes,
        decimals: 1,
    }
}

pub(crate) fn usage_percent(percent: impl Into<f64>) -> Percent {
    Percent {
        percent: percent.into(),
        decimals: 1,
    }
}

pub(crate) fn rounded(value: f64, decimals: u8) -> f64 {
    let scale = 10_f64.powi(i32::from(decimals));
    (value * scale).round() / scale + 0.0
}

fn round_div(value: u64, step: u64) -> u64 {
    value / step + u64::from(value % step >= step.div_ceil(2))
}

fn write_fraction(f: &mut Formatter<'_>, fraction: u64, digits: u32) -> fmt::Result {
    if fraction != 0 {
        let text = format!("{fraction:0width$}", width = digits as usize);
        write!(f, ".{}", text.trim_end_matches('0'))?;
    }
    Ok(())
}

fn fixed(f: &mut Formatter<'_>, value: f64, decimals: u8, unit: &str) -> fmt::Result {
    if !value.is_finite() {
        return f.write_str(MISSING);
    }
    let decimals = decimals.min(MAX_DECIMALS);
    write!(
        f,
        "{:.*}{unit}",
        usize::from(decimals),
        rounded(value, decimals)
    )
}
