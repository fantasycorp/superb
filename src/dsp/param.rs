//! Parameters: declared in a list, read by position, saved and automated
//! by a stable id.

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
/// The voice or effect reads a parameter by its *position* in the list
/// (`p[0]`, `let [cutoff, release] = p.values();`). Hosts, saved projects,
/// presets and automation know it by its *id*: [`id`](Self::id) when you
/// give one, else its name. Give every parameter an id before a plugin
/// ships; after that you may reorder, insert, and rename parameters freely,
/// and a customer's saved songs still find them. Never reuse or change an
/// id.
///
/// The unit constructors pick the usual range: [`hz`](Self::hz) 20 Hz to
/// 20 kHz, [`ms`](Self::ms) 0 to 5 s, [`db`](Self::db) -60 to +12 dB;
/// [`range`](Self::range) changes it. [`toggle`](Self::toggle),
/// [`choice`](Self::choice) and [`int`](Self::int) make stepped
/// parameters: the host shows a switch, a list, or whole numbers, and the
/// value is always a whole number.
///
/// ```
/// use superb::dsp::{Param, Unit};
///
/// const CUTOFF: Param = Param::hz("Cutoff", 1_000.0).id("cutoff");
/// assert_eq!((CUTOFF.min, CUTOFF.max, CUTOFF.unit), (20.0, 20_000.0, Unit::Hz));
/// assert_eq!(CUTOFF.clamp(50_000.0), 20_000.0);
/// // Hz map to 0..1 on a log scale: 632 Hz is halfway from 20 Hz to 20 kHz.
/// assert!((CUTOFF.to_normalized(632.46) - 0.5).abs() < 1e-3);
/// assert!((CUTOFF.from_normalized(0.5) - 632.46).abs() < 0.1);
/// assert_eq!(Param::ms("Attack", 5.0).range(0.0, 2_000.0).max, 2_000.0);
///
/// // Stepped parameters hold whole numbers and show their labels.
/// const WAVE: Param = Param::choice("Wave", &["Saw", "Square", "Sine"], 0).id("wave");
/// assert_eq!(WAVE.clamp(1.4), 1.0);
/// assert_eq!(WAVE.display(2.0), "Sine");
/// assert_eq!(Param::toggle("Sync", true).display(1.0), "On");
/// // The id hosts see is derived from the id string, not the position.
/// assert_eq!(CUTOFF.host_id(), Param::db("Renamed", 0.0).id("cutoff").host_id());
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
    /// The stable id hosts and saved state know it by; empty means the
    /// name. See [`id`](Self::id).
    pub key: &'static str,
    /// How many steps between `min` and `max`: 0 for a continuous value,
    /// 1 for a toggle, `n` for `n + 1` whole values.
    pub steps: u32,
    /// The text for each step of a [`choice`](Self::choice), from `min` up.
    pub labels: &'static [&'static str],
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
            key: "",
            steps: 0,
            labels: &[],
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

    /// A switch: 0 is off, 1 is on.
    pub const fn toggle(name: &'static str, on: bool) -> Self {
        let mut p = Self::new(name, 0.0, 1.0, if on { 1.0 } else { 0.0 });
        p.steps = 1;
        p.labels = &["Off", "On"];
        p
    }

    /// One of `labels`: the value is the chosen label's index, starting at
    /// `default`.
    pub const fn choice(
        name: &'static str,
        labels: &'static [&'static str],
        default: usize,
    ) -> Self {
        let last = if labels.is_empty() {
            0
        } else {
            labels.len() - 1
        };
        let mut p = Self::new(name, 0.0, last as f32, default as f32);
        p.steps = last as u32;
        p.labels = labels;
        p
    }

    /// A whole number from `min` to `max`.
    pub const fn int(name: &'static str, min: i32, max: i32, default: i32) -> Self {
        let mut p = Self::new(name, min as f32, max as f32, default as f32);
        p.steps = if max > min { (max - min) as u32 } else { 0 };
        p
    }

    /// The same parameter, known to hosts and saved state as `key`
    /// (`"cutoff"`, `"filter.res"`). Give one to every parameter of a
    /// plugin you ship.
    pub const fn id(mut self, key: &'static str) -> Self {
        self.key = key;
        self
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

    /// The string the host id is made from: [`key`](Self::key), or the
    /// name when there is none.
    pub const fn stable_key(&self) -> &'static str {
        if self.key.is_empty() {
            self.name
        } else {
            self.key
        }
    }

    /// The id a host (VST3, AU, CLAP) and saved state know this parameter
    /// by: a 30-bit FNV-1a hash of [`stable_key`](Self::stable_key), so it
    /// does not depend on the parameter's position. Ids from 2^30 up are
    /// left for the wrappers' own (MIDI controllers, bypass).
    pub const fn host_id(&self) -> u32 {
        let bytes = self.stable_key().as_bytes();
        let mut hash: u32 = 0x811c_9dc5;
        let mut i = 0;
        while i < bytes.len() {
            hash ^= bytes[i] as u32;
            hash = hash.wrapping_mul(0x0100_0193);
            i += 1;
        }
        // VST3 keeps ids from 2^31 up for the host; the wrappers use 2^30 up.
        hash & 0x3fff_ffff
    }

    /// True for a [`toggle`](Self::toggle), [`choice`](Self::choice) or
    /// [`int`](Self::int).
    pub const fn is_stepped(&self) -> bool {
        self.steps > 0
    }

    /// `value` held to `min..=max` and, for a stepped parameter, rounded to
    /// its nearest step (the default for NaN).
    pub fn clamp(&self, value: f32) -> f32 {
        if value.is_nan() {
            return self.default;
        }
        let v = value.clamp(self.min, self.max);
        if self.is_stepped() {
            v.round().clamp(self.min, self.max)
        } else {
            v
        }
    }

    /// Whether hosts should show and automate it on a log scale (Hz).
    pub fn is_log(&self) -> bool {
        !self.is_stepped() && self.unit == Unit::Hz && self.min > 0.0 && self.max > self.min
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
            self.clamp(self.min + n * (self.max - self.min))
        }
    }

    /// The value as a host or an editor shows it: a choice's label, On or
    /// Off, a whole number, or the number with its unit (`"1.2 kHz"` style
    /// rounding: `"1200 Hz"`, `"-6.0 dB"`).
    pub fn display(&self, plain: f32) -> String {
        let v = self.clamp(plain);
        if self.is_stepped() {
            let index = (v - self.min).round() as usize;
            if let Some(label) = self.labels.get(index) {
                return (*label).to_string();
            }
            return with_unit(format!("{}", v as i64), self.unit);
        }
        let number = match self.unit {
            Unit::Hz | Unit::Ms if v.abs() >= 100.0 => format!("{v:.0}"),
            Unit::Hz | Unit::Ms => format!("{v:.1}"),
            Unit::Db if v.abs() >= 10.0 => format!("{v:.1}"),
            _ => format!("{v:.2}"),
        };
        with_unit(number, self.unit)
    }

    /// The plain value written as `text`: a choice's label (any case),
    /// on/off, or a number with or without its unit. `None` when it is
    /// none of those.
    pub fn parse(&self, text: &str) -> Option<f32> {
        let text = text.trim();
        if let Some(i) = self
            .labels
            .iter()
            .position(|l| l.eq_ignore_ascii_case(text))
        {
            return Some(self.clamp(self.min + i as f32));
        }
        let end = text
            .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')))
            .unwrap_or(text.len());
        let number: f32 = text[..end].parse().ok()?;
        let scale = if text[end..].trim_start().starts_with(['k', 'K']) {
            1_000.0
        } else {
            1.0
        };
        Some(self.clamp(number * scale))
    }
}

fn with_unit(number: String, unit: Unit) -> String {
    if unit.label().is_empty() {
        number
    } else {
        format!("{number} {}", unit.label())
    }
}

/// Where the host's song is, as a processor sees it at the start of a
/// block. Hosts that do not say leave the defaults (stopped, 120 BPM, 4/4,
/// beat 0).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transport {
    /// The host is playing.
    pub playing: bool,
    /// The host is recording.
    pub recording: bool,
    /// Beats per minute.
    pub tempo: f64,
    /// The block's first frame, in quarter notes from the song's start.
    pub beat: f64,
    /// Where the current bar starts, in quarter notes.
    pub bar_start: f64,
    /// Time signature: beats in a bar.
    pub numerator: u32,
    /// Time signature: the note value of a beat (4 is a quarter).
    pub denominator: u32,
    /// The host is looping, from `loop_start` to `loop_end` (quarter notes).
    pub looping: bool,
    /// Where the loop starts, in quarter notes.
    pub loop_start: f64,
    /// Where the loop ends, in quarter notes.
    pub loop_end: f64,
}

impl Default for Transport {
    fn default() -> Self {
        Self {
            playing: false,
            recording: false,
            tempo: 120.0,
            beat: 0.0,
            bar_start: 0.0,
            numerator: 4,
            denominator: 4,
            looping: false,
            loop_start: 0.0,
            loop_end: 0.0,
        }
    }
}

impl Transport {
    /// Frames in one quarter note at `rate`: for tempo-synced delays and
    /// LFOs.
    pub fn frames_per_beat(&self, rate: f32) -> f32 {
        (f64::from(rate) * 60.0 / self.tempo.max(1.0)) as f32
    }

    /// How far the song moves in one frame at `rate`, in quarter notes.
    pub(crate) fn beats_per_frame(&self, rate: f32) -> f64 {
        self.tempo.max(1.0) / 60.0 / f64::from(rate.max(1.0))
    }

    /// The loop's end, when playing from `beat` to `end` crosses it.
    pub(crate) fn loop_end_within(&self, beat: f64, end: f64) -> Option<f64> {
        let loops = self.playing && self.looping && self.loop_end > self.loop_start;
        // A stretch longer than the whole loop would wrap twice; the second
        // time is let go.
        (loops && beat < self.loop_end && end >= self.loop_end).then_some(self.loop_end)
    }

    /// Where the song is `frames` later at the same tempo, around the loop
    /// if there is one. The same place while stopped.
    pub(crate) fn after(mut self, frames: usize, rate: f32) -> Self {
        if !self.playing || frames == 0 {
            return self;
        }
        let end = self.beat + frames as f64 * self.beats_per_frame(rate);
        match self.loop_end_within(self.beat, end) {
            Some(loop_end) => {
                let length = loop_end - self.loop_start;
                self.beat = self.loop_start + (end - loop_end);
                self.bar_start -= length;
            }
            None => self.beat = end,
        }
        let bar = f64::from(self.numerator) * 4.0 / f64::from(self.denominator.max(1));
        if bar > 0.0 && self.beat >= self.bar_start + bar {
            self.bar_start += ((self.beat - self.bar_start) / bar).floor() * bar;
        }
        self
    }
}

/// The last value of every MIDI controller on every channel, 0..1 (pitch
/// bend -1..1), as the processor has heard them.
#[derive(Clone, Debug)]
pub struct Controllers {
    cc: [[f32; 128]; 16],
    bend: [f32; 16],
    pressure: [f32; 16],
}

impl Default for Controllers {
    fn default() -> Self {
        let mut cc = [[0.0; 128]; 16];
        for channel in cc.iter_mut() {
            channel[7] = 100.0 / 127.0; // volume
            channel[10] = 0.5; // pan
            channel[11] = 1.0; // expression
        }
        Self {
            cc,
            bend: [0.0; 16],
            pressure: [0.0; 16],
        }
    }
}

impl Controllers {
    /// Controller `number` (0..=127) on `channel`, 0..1.
    pub fn cc(&self, channel: u8, number: u8) -> f32 {
        self.cc[usize::from(channel & 15)][usize::from(number & 127)]
    }

    /// The mod wheel (CC 1) on `channel`.
    pub fn mod_wheel(&self, channel: u8) -> f32 {
        self.cc(channel, 1)
    }

    /// The sustain pedal (CC 64) is down on `channel`.
    pub fn sustain(&self, channel: u8) -> bool {
        self.cc(channel, 64) >= 0.5
    }

    /// Pitch bend on `channel`, -1..1.
    pub fn pitch_bend(&self, channel: u8) -> f32 {
        self.bend[usize::from(channel & 15)]
    }

    /// Channel pressure (aftertouch) on `channel`, 0..1.
    pub fn pressure(&self, channel: u8) -> f32 {
        self.pressure[usize::from(channel & 15)]
    }

    pub(crate) fn set_cc(&mut self, channel: u8, number: u8, value: f32) {
        self.cc[usize::from(channel & 15)][usize::from(number & 127)] = value.clamp(0.0, 1.0);
    }

    pub(crate) fn set_bend(&mut self, channel: u8, value: f32) {
        self.bend[usize::from(channel & 15)] = value.clamp(-1.0, 1.0);
    }

    pub(crate) fn set_pressure(&mut self, channel: u8, value: f32) {
        self.pressure[usize::from(channel & 15)] = value.clamp(0.0, 1.0);
    }
}

/// The current parameter values, the sample rate, the host's transport and
/// the MIDI controllers, as a voice or an effect sees them. Take the values
/// all at once in declaration order, `let [cutoff, release] = p.values();`,
/// or one by position, `p[0]`.
#[derive(Clone, Debug)]
pub struct Params {
    /// Frames per second, as `f32` for the DSP.
    pub rate: f32,
    /// The host's song position and tempo at the start of this block.
    pub transport: Transport,
    /// MIDI controllers, pitch bend and pressure.
    pub midi: Controllers,
    values: Vec<f32>,
}

impl Params {
    /// Every parameter at its default.
    pub fn new(specs: &[Param], rate: f32) -> Self {
        Self {
            rate,
            transport: Transport::default(),
            midi: Controllers::default(),
            values: specs.iter().map(|p| p.default).collect(),
        }
    }

    /// The first `N` values, in declaration order. Never allocates. A debug
    /// build panics when `N` is more than there are parameters (a release
    /// build reads 0 for those), so a destructuring that does not match the
    /// list is caught the first time it runs.
    pub fn values<const N: usize>(&self) -> [f32; N] {
        debug_assert!(
            N <= self.values.len(),
            "p.values::<{N}>() but the plugin declares {} parameters",
            self.values.len()
        );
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

    /// A toggle at position `id` is on.
    pub fn on(&self, id: u32) -> bool {
        self.get(id).is_some_and(|v| v >= 0.5)
    }

    /// A choice or int at position `id`, as a whole number.
    pub fn index(&self, id: u32) -> usize {
        self.get(id).map_or(0, |v| v.max(0.0).round() as usize)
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

/// A named set of parameter values a plugin ships with. Values are keyed
/// by [`Param::stable_key`], so a preset keeps working when parameters
/// move; a parameter the preset does not name goes to its default.
///
/// ```
/// use superb::dsp::{Param, Preset};
///
/// const PARAMS: &[Param] = &[Param::hz("Cutoff", 1_200.0).id("cutoff"), Param::ms("Release", 250.0).id("release")];
/// const DARK: Preset = Preset::new("Dark", &[("cutoff", 300.0)]);
/// assert_eq!(DARK.values(PARAMS), vec![300.0, 250.0]);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Preset {
    /// The name hosts and editors show.
    pub name: &'static str,
    /// `(stable key, plain value)` pairs.
    pub values: &'static [(&'static str, f32)],
}

impl Preset {
    /// A preset called `name` setting the parameters `values` names.
    pub const fn new(name: &'static str, values: &'static [(&'static str, f32)]) -> Self {
        Self { name, values }
    }

    /// Every parameter's value under this preset, in declaration order.
    pub fn values(&self, specs: &[Param]) -> Vec<f32> {
        specs
            .iter()
            .map(|p| {
                self.values
                    .iter()
                    .find(|(k, _)| *k == p.stable_key())
                    .map_or(p.default, |&(_, v)| p.clamp(v))
            })
            .collect()
    }
}

/// Checks that every parameter has a sane range and default, and that no
/// two share a host id.
pub(crate) fn check(specs: &[Param]) -> crate::primitives::Result<()> {
    use crate::primitives::SuperbError;
    for (i, p) in specs.iter().enumerate() {
        if p.default.is_nan() || p.default < p.min || p.default > p.max {
            return Err(SuperbError::InvalidArgument {
                what: "a parameter's default must lie within min..=max",
            });
        }
        if p.unit == Unit::Hz && !p.is_stepped() && p.min <= 0.0 {
            return Err(SuperbError::InvalidArgument {
                what: "a frequency parameter needs a minimum above 0 Hz",
            });
        }
        if specs[..i].iter().any(|q| q.host_id() == p.host_id()) {
            return Err(SuperbError::InvalidArgument {
                what: "two parameters share an id: give each a different Param::id",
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
        let [a] = p.values();
        assert_eq!(a, 0.0);
        assert!(!p.set(2, 1.0));
        assert_eq!(p.len(), 2);
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "declares 2 parameters")]
    fn reading_more_values_than_declared_is_caught_in_debug() {
        let p = Params::new(&[A, B], 48_000.0);
        let [_, _, _] = p.values();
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
    fn stepped_parameters_round_and_show_labels() {
        let wave = Param::choice("Wave", &["Saw", "Square", "Sine"], 1);
        assert_eq!(
            (wave.min, wave.max, wave.steps, wave.default),
            (0.0, 2.0, 2, 1.0)
        );
        assert_eq!(wave.from_normalized(0.8), 2.0);
        assert_eq!(wave.to_normalized(1.0), 0.5);
        assert_eq!(wave.display(0.2), "Saw");
        assert_eq!(wave.parse("sine"), Some(2.0));
        let octave = Param::int("Octave", -2, 2, 0);
        assert_eq!(octave.clamp(1.6), 2.0);
        assert_eq!(octave.display(-1.0), "-1");
        let sync = Param::toggle("Sync", false);
        assert_eq!(sync.display(0.0), "Off");
        assert_eq!(sync.parse("on"), Some(1.0));
        assert!(!Param::hz("f", 100.0).is_stepped());
    }

    #[test]
    fn host_ids_follow_the_key_not_the_position() {
        let a = Param::hz("Cutoff", 100.0).id("cutoff");
        let b = Param::hz("Filter Cutoff", 100.0).id("cutoff");
        assert_eq!(a.host_id(), b.host_id());
        assert_ne!(a.host_id(), Param::hz("Cutoff", 100.0).host_id());
        assert!(a.host_id() < 0x4000_0000);
        assert!(check(&[a, Param::ms("Release", 1.0)]).is_ok());
        assert!(check(&[a, b]).is_err());
    }

    #[test]
    fn display_and_parse_units() {
        let f = Param::hz("f", 1_000.0);
        assert_eq!(f.display(1_200.0), "1200 Hz");
        assert_eq!(f.parse("1.5 kHz"), Some(1_500.0));
        assert_eq!(Param::db("g", 0.0).display(-6.0), "-6.00 dB");
        assert_eq!(f.parse("loud"), None);
    }

    #[test]
    fn defaults_must_be_in_range() {
        assert!(check(&[A, B]).is_ok());
        assert!(check(&[Param::new("x", 0.0, 1.0, 2.0)]).is_err());
        assert!(check(&[Param::hz("f", 1.0).range(0.0, 10.0)]).is_err());
    }

    #[test]
    fn transport_frames_per_beat() {
        let t = Transport {
            tempo: 120.0,
            ..Transport::default()
        };
        assert_eq!(t.frames_per_beat(48_000.0), 24_000.0);
    }
}
