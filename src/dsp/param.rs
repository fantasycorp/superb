//! Parameters: declared in a list, read by position.

use core::ops::Index;

/// What a parameter's plain value measures; hosts show it beside the value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Unit {
    /// A plain number (a ratio, a 0..1 amount).
    None,
    /// Hertz. Shown and automated on a logarithmic scale.
    Hz,
    /// Milliseconds.
    Ms,
    /// Decibels.
    Db,
}

impl Unit {
    /// The unit's label, empty for [`Unit::None`].
    pub const fn label(self) -> &'static str {
        match self {
            Unit::None => "",
            Unit::Hz => "Hz",
            Unit::Ms => "ms",
            Unit::Db => "dB",
        }
    }
}

/// One parameter of a plugin, in plain units.
///
/// A parameter is known by its position in the plugin's list (0, 1, 2,
/// ...), which is also its saved and automated identity (a VST3
/// `ParamID`): add new parameters at the end once a plugin is in use.
///
/// The unit constructors pick the usual range: [`hz`](Self::hz) 20 Hz to
/// 20 kHz, [`ms`](Self::ms) 0 to 5 s, [`db`](Self::db) -60 to +12 dB;
/// [`range`](Self::range) changes it.
///
/// ```
/// use superb::dsp::{Param, Unit};
///
/// const CUTOFF: Param = Param::hz("Cutoff", 1_000.0);
/// assert_eq!((CUTOFF.min, CUTOFF.max, CUTOFF.unit), (20.0, 20_000.0, Unit::Hz));
/// assert_eq!(CUTOFF.clamp(50_000.0), 20_000.0);
/// // Hz map to 0..1 on a log scale: 632 Hz is halfway from 20 Hz to 20 kHz.
/// assert!((CUTOFF.to_normalized(632.46) - 0.5).abs() < 1e-3);
/// assert!((CUTOFF.from_normalized(0.5) - 632.46).abs() < 0.1);
/// assert_eq!(Param::ms("Attack", 5.0).range(0.0, 2_000.0).max, 2_000.0);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Param {
    /// The name a host shows.
    pub name: &'static str,
    /// Lowest plain value.
    pub min: f32,
    /// Highest plain value.
    pub max: f32,
    /// Value at creation.
    pub default: f32,
    /// What the value measures.
    pub unit: Unit,
}

impl Param {
    /// A plain number from `min` to `max`.
    pub const fn new(name: &'static str, min: f32, max: f32, default: f32) -> Self {
        Self {
            name,
            min,
            max,
            default,
            unit: Unit::None,
        }
    }

    /// A frequency, 20 Hz to 20 kHz, on a log scale.
    pub const fn hz(name: &'static str, default: f32) -> Self {
        Self::new(name, 20.0, 20_000.0, default).with_unit(Unit::Hz)
    }

    /// A time, 0 to 5000 ms.
    pub const fn ms(name: &'static str, default: f32) -> Self {
        Self::new(name, 0.0, 5_000.0, default).with_unit(Unit::Ms)
    }

    /// A level, -60 to +12 dB.
    pub const fn db(name: &'static str, default: f32) -> Self {
        Self::new(name, -60.0, 12.0, default).with_unit(Unit::Db)
    }

    /// The same parameter over `min..=max` (above 0 for Hz).
    pub const fn range(mut self, min: f32, max: f32) -> Self {
        self.min = min;
        self.max = max;
        self
    }

    /// The same parameter with another unit.
    pub const fn with_unit(mut self, unit: Unit) -> Self {
        self.unit = unit;
        self
    }

    /// `value` held to `min..=max` (the default for NaN).
    pub fn clamp(&self, value: f32) -> f32 {
        if value.is_nan() {
            self.default
        } else {
            value.clamp(self.min, self.max)
        }
    }

    fn is_log(&self) -> bool {
        self.unit == Unit::Hz && self.min > 0.0 && self.max > self.min
    }

    /// The plain value as 0..1, the way hosts automate it.
    pub fn to_normalized(&self, plain: f32) -> f32 {
        let v = self.clamp(plain);
        if self.max <= self.min {
            0.0
        } else if self.is_log() {
            (v / self.min).ln() / (self.max / self.min).ln()
        } else {
            (v - self.min) / (self.max - self.min)
        }
    }

    /// The 0..1 value as a plain one.
    pub fn from_normalized(&self, normalized: f32) -> f32 {
        let n = if normalized.is_nan() {
            0.0
        } else {
            normalized.clamp(0.0, 1.0)
        };
        if self.is_log() {
            self.min * (self.max / self.min).powf(n)
        } else {
            self.min + n * (self.max - self.min)
        }
    }
}

/// The current parameter values and the sample rate, as a voice sees them.
/// Take them all at once in declaration order,
/// `let [cutoff, release] = p.values();`, or one by position, `p[0]`.
#[derive(Clone, Debug)]
pub struct Params {
    /// Frames per second, as `f32` for the DSP.
    pub rate: f32,
    values: Vec<f32>,
}

impl Params {
    /// Every parameter at its default.
    pub fn new(specs: &[Param], rate: f32) -> Self {
        Self {
            rate,
            values: specs.iter().map(|p| p.default).collect(),
        }
    }

    /// The first `N` values, in declaration order (0 for any past the
    /// end). Never allocates.
    pub fn values<const N: usize>(&self) -> [f32; N] {
        core::array::from_fn(|i| self.values.get(i).copied().unwrap_or(0.0))
    }

    /// The value of the parameter at position `id`, if there is one.
    pub fn get(&self, id: u32) -> Option<f32> {
        self.values.get(id as usize).copied()
    }

    /// Sets the parameter at position `id` (already clamped by the
    /// caller); false when there is none.
    pub fn set(&mut self, id: u32, value: f32) -> bool {
        match self.values.get_mut(id as usize) {
            Some(v) => {
                *v = value;
                true
            }
            None => false,
        }
    }

    /// How many parameters there are.
    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// True when there are none.
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}

impl Index<usize> for Params {
    type Output = f32;

    fn index(&self, position: usize) -> &f32 {
        &self.values[position]
    }
}

/// Checks that every parameter has a sane range and default.
pub(crate) fn check(specs: &[Param]) -> crate::primitives::Result<()> {
    use crate::primitives::SuperbError;
    for p in specs {
        if p.default.is_nan() || p.default < p.min || p.default > p.max {
            return Err(SuperbError::InvalidArgument {
                what: "a parameter's default must lie within min..=max",
            });
        }
        if p.unit == Unit::Hz && p.min <= 0.0 {
            return Err(SuperbError::InvalidArgument {
                what: "a frequency parameter needs a minimum above 0 Hz",
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Param = Param::new("a", -1.0, 1.0, 0.0);
    const B: Param = Param::ms("b", 10.0).range(0.0, 100.0);

    #[test]
    fn values_are_read_by_position() {
        let mut p = Params::new(&[A, B], 48_000.0);
        assert_eq!(p.values(), [0.0, 10.0]);
        assert!(p.set(1, 20.0));
        assert_eq!(p[1], 20.0);
        let [a, b, past] = p.values();
        assert_eq!((a, b, past), (0.0, 20.0, 0.0));
        assert!(!p.set(2, 1.0));
        assert_eq!(p.len(), 2);
    }

    #[test]
    fn linear_mapping_round_trips() {
        for v in [-1.0, -0.25, 0.0, 0.9, 1.0] {
            assert!((A.from_normalized(A.to_normalized(v)) - v).abs() < 1e-6);
        }
        assert_eq!(A.to_normalized(5.0), 1.0);
        assert_eq!(B.unit.label(), "ms");
        assert_eq!(
            (Param::db("g", 0.0).min, Param::db("g", 0.0).max),
            (-60.0, 12.0)
        );
    }

    #[test]
    fn defaults_must_be_in_range() {
        assert!(check(&[A, B]).is_ok());
        assert!(check(&[Param::new("x", 0.0, 1.0, 2.0)]).is_err());
        assert!(check(&[Param::hz("f", 1.0).range(0.0, 10.0)]).is_err());
    }
}
