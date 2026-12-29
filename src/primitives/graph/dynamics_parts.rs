//! The parts dynamics processors are made of: hear a level, look up how far
//! to turn it down, decide how fast, apply it. The nodes in
//! [`dynamics`](super::dynamics) are built from these, and plugin authors
//! get the same ones from [`superb::dsp`](crate::dsp), their public home.
//!
//! Each starts as `Default::default()`. The ones that hold audio have an
//! `activate` that allocates; nothing else here does.

use crate::primitives::analysis::filter::Biquad;
use crate::primitives::buffers::gain::{linear_to_db, SILENCE_DB};

/// The one-pole coefficient that gets 63% of the way in `ms`
/// milliseconds; 0 for an instant move.
fn coefficient(ms: f32, rate: f32) -> f32 {
    if ms <= 0.0 {
        0.0
    } else {
        (-1.0 / (ms * 0.001 * rate)).exp()
    }
}

/// A time as a one-pole coefficient, worked out again only when the time
/// or the sample rate changes.
#[derive(Clone, Copy, Debug, Default)]
struct Glide {
    ms: f32,
    rate: f32,
    coefficient: f32,
}

impl Glide {
    #[inline]
    fn at(&mut self, ms: f32, rate: f32) -> f32 {
        if ms != self.ms || rate != self.rate {
            *self = Glide {
                ms,
                rate,
                coefficient: coefficient(ms, rate),
            };
        }
        self.coefficient
    }
}

/// What a [`Detector`] measures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Level {
    /// The loudest sample: catches every hit.
    #[default]
    Peak,
    /// The average power: closer to how loud it sounds, slower to react.
    Rms,
}

/// Hears how loud a signal is, in dBFS: the first step of a compressor, a
/// limiter, a gate or a ducker.
///
/// Give it one sample from every channel at a time. It answers with one
/// level for all of them, so turning every channel down by the same amount
/// keeps the stereo image still. To key from a side chain, give it the side
/// chain's samples instead.
///
/// ```
/// use superb::dsp::{Detector, Level};
///
/// let mut detector = Detector::default();
/// // The louder channel counts, and a peak registers at once.
/// let level = detector.next([0.1, -0.5], Level::Peak, 100.0, 48_000.0);
/// assert!((level + 6.02).abs() < 0.01);
/// // Then it lets go over the time given.
/// let later = (0..4_800).map(|_| detector.next([0.0, 0.0], Level::Peak, 100.0, 48_000.0)).last().unwrap();
/// assert!((later + 14.7).abs() < 0.1);
/// ```
#[derive(Clone, Debug, Default)]
pub struct Detector {
    glide: Glide,
    measures: Level,
    /// The peak, linear, or the mean square.
    heard: f32,
}

impl Detector {
    /// Hears one sample of each channel and returns the level now, in dBFS
    /// (-120 for silence).
    ///
    /// `ms` is how long a [`Level::Peak`] takes to let go, or the time an
    /// [`Level::Rms`] averages over (10 to 300 is usual). A sample that is
    /// not a number is heard as silence.
    #[inline]
    pub fn next(
        &mut self,
        samples: impl IntoIterator<Item = f32>,
        level: Level,
        ms: f32,
        rate: f32,
    ) -> f32 {
        if level != self.measures {
            self.measures = level;
            self.heard = match level {
                Level::Peak => self.heard.sqrt(),
                Level::Rms => self.heard * self.heard,
            };
        }
        let c = self.glide.at(ms, rate);
        let samples = samples.into_iter();
        let now = match level {
            Level::Peak => samples.fold(0.0f32, |m, x| m.max(x.abs())),
            Level::Rms => {
                let (sum, n) = samples.fold((0.0f32, 0u32), |(sum, n), x| (sum + x * x, n + 1));
                sum / n.max(1) as f32
            }
        };
        let now = if now.is_finite() { now } else { 0.0 };
        self.heard = if level == Level::Peak && now > self.heard {
            now
        } else {
            now + c * (self.heard - now)
        };
        match level {
            Level::Peak => linear_to_db(self.heard),
            Level::Rms if self.heard > 0.0 => (10.0 * self.heard.log10()).max(SILENCE_DB),
            Level::Rms => SILENCE_DB,
        }
    }

    /// Forgets what it heard.
    pub fn reset(&mut self) {
        self.heard = 0.0;
    }
}

/// How far to turn a level down: the threshold, ratio and knee of a
/// compressor ([`compress`](Self::compress)) or an expander and gate
/// ([`expand`](Self::expand)). It only does the arithmetic; how fast the
/// gain follows is [`Ballistics`].
///
/// ```
/// use superb::dsp::GainCurve;
///
/// let curve = GainCurve { threshold: -20.0, ratio: 4.0, knee: 0.0 };
/// assert_eq!(curve.compress(-30.0), 0.0);  // under the threshold: untouched
/// assert_eq!(curve.compress(-8.0), 9.0);   // 12 dB over at 4:1 leaves 3, takes 9
/// assert_eq!(curve.expand(-22.0), 6.0);    // 2 dB under at 1:4 becomes 8 under
///
/// // An infinite ratio is a limiter, or a gate.
/// let limit = GainCurve { ratio: f32::INFINITY, ..curve };
/// assert_eq!(limit.compress(-8.0), 12.0);
/// assert_eq!(limit.expand(-22.0).min(60.0), 60.0);  // a gate with a 60 dB range
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GainCurve {
    /// Where it starts to act, in dBFS.
    pub threshold: f32,
    /// How hard: 4 is 4:1. Below 1 counts as 1, which does nothing.
    pub ratio: f32,
    /// How gradually it starts, in dB centred on the threshold. 0 is a
    /// hard corner.
    pub knee: f32,
}

impl GainCurve {
    /// How many dB a compressor takes off a signal at `level` dBFS. Zero
    /// or more.
    #[inline]
    pub fn compress(&self, level: f32) -> f32 {
        self.bend(level - self.threshold, 1.0 - 1.0 / self.ratio.max(1.0))
    }

    /// How many dB an expander takes off a signal at `level` dBFS. Zero or
    /// more, and without limit: cap it at the range you want with `min`.
    #[inline]
    pub fn expand(&self, level: f32) -> f32 {
        self.bend(self.threshold - level, self.ratio.max(1.0) - 1.0)
    }

    /// `slope` dB for each dB past the threshold, eased in over the knee.
    #[inline]
    fn bend(&self, past: f32, slope: f32) -> f32 {
        let half = self.knee.max(0.0) / 2.0;
        if past <= -half {
            0.0
        } else if past < half {
            let x = past + half;
            slope * x * x / (2.0 * self.knee)
        } else {
            slope * past
        }
    }
}

/// How fast a gain follows what is asked of it: attack while the
/// reduction grows, release while it shrinks. Each time is how long 63% of
/// a move takes.
///
/// A gate's words are the other way round, since its attack is opening:
/// give it the release first.
///
/// ```
/// use superb::dsp::Ballistics;
///
/// let mut gain = Ballistics::default();
/// // Asked for 10 dB of reduction, it is 63% there after one attack time.
/// let after = (0..480).map(|_| gain.next(10.0, 10.0, 200.0, 48_000.0)).last().unwrap();
/// assert!((after - 6.3).abs() < 0.05);
/// // Asked for none, it lets go twenty times slower.
/// let after = (0..480).map(|_| gain.next(0.0, 10.0, 200.0, 48_000.0)).last().unwrap();
/// assert!((after - 6.0).abs() < 0.05);
/// ```
#[derive(Clone, Debug, Default)]
pub struct Ballistics {
    attack: Glide,
    release: Glide,
    value: f32,
}

impl Ballistics {
    /// The reduction now, in dB, on its way to `wanted` dB. A time of 0 is
    /// instant.
    #[inline]
    pub fn next(&mut self, wanted: f32, attack_ms: f32, release_ms: f32, rate: f32) -> f32 {
        let c = if wanted > self.value {
            self.attack.at(attack_ms, rate)
        } else {
            self.release.at(release_ms, rate)
        };
        self.value = wanted + c * (self.value - wanted);
        self.value
    }

    /// The reduction now, in dB: what a gain-reduction meter shows.
    pub fn value(&self) -> f32 {
        self.value
    }

    /// Jumps to `value` dB with no glide.
    pub fn reset(&mut self, value: f32) {
        self.value = value;
    }
}

/// Sees a peak coming: delays the audio a few milliseconds and brings the
/// reduction down before the peak arrives, so a limiter never lets it
/// through and never clicks.
///
/// Call [`activate`](Self::activate) from
/// [`Effect::activate`](crate::dsp::Effect::activate), and return
/// [`latency`](Self::latency) from
/// [`Effect::latency`](crate::dsp::Effect::latency) so the host lines
/// everything else up.
///
/// ```
/// use superb::dsp::*;
///
/// /// A brickwall limiter.
/// #[derive(Default)]
/// struct Brickwall { lookahead: Lookahead, release: Ballistics }
///
/// impl Effect for Brickwall {
///     const PARAMS: &[Param] = &[Param::db("Ceiling", -6.0).id("ceiling")];
///
///     fn activate(&mut self, rate: f32, _max_frames: usize) {
///         self.lookahead.activate(MAX_CHANNELS, 5.0, 0, rate);
///     }
///     fn latency(&self) -> u32 {
///         self.lookahead.latency()
///     }
///     fn reset(&mut self) {
///         self.lookahead.reset();
///         self.release.reset(0.0);
///     }
///     fn process(&mut self, planes: &mut [&mut [f32]], p: &Params) {
///         let [ceiling] = p.values();
///         for i in 0..planes.first().map_or(0, |plane| plane.len()) {
///             let peak = planes.iter().fold(0.0f32, |m, plane| m.max(plane[i].abs()));
///             let over = (linear_to_db(peak) - ceiling).max(0.0);
///             let ramp = self.lookahead.next(over, planes.iter_mut().map(|plane| &mut plane[i]));
///             let gain = db_to_linear(-self.release.next(ramp, 0.0, 50.0, p.rate));
///             planes.iter_mut().for_each(|plane| plane[i] *= gain);
///         }
///     }
/// }
///
/// let mut limiter = Fx::<Brickwall>::new();
/// limiter.activate(48_000.0, 1_024)?;
/// assert_eq!(limiter.latency(), 240);  // 5 ms
/// let mut audio = vec![0.1; 1_024];
/// audio[500] = 1.0;
/// limiter.process(&mut [&mut audio[..]], &[]);
/// assert!((audio[740] - db_to_linear(-6.0)).abs() < 1e-4);  // the peak, 5 ms later
/// # Ok::<(), superb::primitives::SuperbError>(())
/// ```
#[derive(Clone, Debug, Default)]
pub struct Lookahead {
    /// The audio on its way through: one ring per channel.
    delay: Vec<Vec<f32>>,
    /// The reduction wanted at each upcoming frame.
    wanted: Vec<f32>,
    /// Places in `wanted` whose values only fall: the sliding maximum.
    falling: Vec<usize>,
    head: usize,
    count: usize,
    /// The sliding maximum at each frame, for the running average.
    maxima: Vec<f32>,
    sum: f32,
    latency: usize,
    at: usize,
}

impl Lookahead {
    /// Gets ready to look `ms` milliseconds ahead over up to `channels`
    /// channels. Allocates.
    ///
    /// `lag` is how many frames late the reduction you will ask for is: 0
    /// when you work it out from the same sample, or
    /// [`TruePeakMeter::lag`](crate::dsp::TruePeakMeter::lag) when it comes
    /// from a true-peak meter.
    pub fn activate(&mut self, channels: usize, ms: f32, lag: usize, rate: f32) {
        let frames = ((ms * 0.001 * rate) as usize).max(1);
        self.latency = frames + lag;
        self.delay = vec![vec![0.0; self.latency]; channels];
        // One more than the average below: the frame coming out now counts
        // until it is out.
        self.wanted = vec![0.0; frames + 1];
        self.falling = vec![0; frames + 1];
        self.maxima = vec![0.0; frames];
        self.reset();
    }

    /// How many frames late the audio comes out.
    pub fn latency(&self) -> u32 {
        self.latency as u32
    }

    /// Takes one sample of each channel with the reduction it needs in dB,
    /// swaps each for the one from [`latency`](Self::latency) frames ago,
    /// and returns the reduction to apply to those: a ramp that is all the
    /// way down when the sample that needed it comes out.
    ///
    /// Before [`activate`](Self::activate) it changes nothing. A channel
    /// past the count given there comes out silent.
    #[inline]
    pub fn next<'a>(&mut self, wanted: f32, samples: impl IntoIterator<Item = &'a mut f32>) -> f32 {
        let wanted = if wanted.is_finite() {
            wanted.max(0.0)
        } else {
            0.0
        };
        if self.wanted.is_empty() {
            return wanted;
        }
        let maximum = self.maximum(wanted);
        let slot = self.at % self.maxima.len();
        self.sum += maximum - self.maxima[slot];
        self.maxima[slot] = maximum;
        let at = self.at % self.latency;
        let mut rings = self.delay.iter_mut();
        for sample in samples {
            *sample = match rings.next() {
                Some(ring) => core::mem::replace(&mut ring[at], *sample),
                None => 0.0,
            };
        }
        self.at = self.at.wrapping_add(1);
        (self.sum / self.maxima.len() as f32).max(0.0)
    }

    /// The most asked for over the frames ahead, `wanted` included (a
    /// monotonic queue over a ring).
    #[inline]
    fn maximum(&mut self, wanted: f32) -> f32 {
        let l = self.wanted.len();
        let at = self.at % l;
        // The place leaving the window.
        if self.count > 0 && self.falling[self.head] == at {
            self.head = (self.head + 1) % l;
            self.count -= 1;
        }
        // Drop everything smaller than the newcomer from the back.
        while self.count > 0 {
            let back = (self.head + self.count - 1) % l;
            if self.wanted[self.falling[back]] > wanted {
                break;
            }
            self.count -= 1;
        }
        self.wanted[at] = wanted;
        self.falling[(self.head + self.count) % l] = at;
        self.count += 1;
        self.wanted[self.falling[self.head]]
    }

    /// Forgets the audio and the peaks it was holding.
    pub fn reset(&mut self) {
        self.delay.iter_mut().for_each(|ring| ring.fill(0.0));
        self.wanted.fill(0.0);
        self.maxima.fill(0.0);
        self.head = 0;
        self.count = 0;
        self.sum = 0.0;
        self.at = 0;
    }
}

/// Keeps what is above a frequency (12 dB an octave). In front of a
/// [`Detector`] it stops the bass from pumping a compressor. One per
/// channel.
///
/// ```
/// use superb::dsp::Highpass;
///
/// let mut filter = Highpass::default();
/// // A constant, the lowest frequency there is, dies away.
/// let last = (0..4_800).map(|_| filter.next(1.0, 100.0, 48_000.0)).last().unwrap();
/// assert!(last.abs() < 1e-3);
/// ```
#[derive(Clone, Debug, Default)]
pub struct Highpass(Tuned);

impl Highpass {
    /// Filters one sample. `cutoff` is in Hz.
    #[inline]
    pub fn next(&mut self, input: f32, cutoff: f32, rate: f32) -> f32 {
        let q = core::f32::consts::FRAC_1_SQRT_2;
        self.0.next(input, [cutoff, q, rate], Biquad::high_pass)
    }

    /// Clears the filter's memory.
    pub fn reset(&mut self) {
        self.0.filter.reset();
    }
}

/// Keeps a band around a frequency, at its own level, and turns down the
/// rest. In front of a [`Detector`] it makes a compressor react to one
/// sound: a de-esser listens around 6 kHz. One per channel.
///
/// ```
/// use superb::dsp::Bandpass;
///
/// let loudest = |hz: f32| {
///     let mut filter = Bandpass::default();
///     let tone = (0..9_600).map(|i| (std::f32::consts::TAU * hz * i as f32 / 48_000.0).sin());
///     let out = tone.map(|x| filter.next(x, 6_000.0, 1.0, 48_000.0));
///     out.skip(4_800).fold(0.0f32, |m, x| m.max(x.abs()))
/// };
/// assert!(loudest(6_000.0) > 0.98);
/// assert!(loudest(200.0) < 0.05);
/// ```
#[derive(Clone, Debug, Default)]
pub struct Bandpass(Tuned);

impl Bandpass {
    /// Filters one sample. `hz` is the middle of the band; a higher `q`
    /// makes it narrower (1 is a bit over an octave).
    #[inline]
    pub fn next(&mut self, input: f32, hz: f32, q: f32, rate: f32) -> f32 {
        self.0.next(input, [hz, q, rate], Biquad::band_pass)
    }

    /// Clears the filter's memory.
    pub fn reset(&mut self) {
        self.0.filter.reset();
    }
}

/// A biquad designed again only when its settings change, keeping what it
/// holds so a moving frequency does not click.
#[derive(Clone, Debug, Default)]
struct Tuned {
    filter: Biquad,
    /// Frequency, Q and sample rate it was designed for.
    designed: [f32; 3],
}

impl Tuned {
    #[inline]
    fn next(&mut self, x: f32, wanted: [f32; 3], design: fn(f64, f64, f64) -> Biquad) -> f32 {
        if wanted != self.designed {
            self.designed = wanted;
            let [hz, q, rate] = wanted.map(f64::from);
            let hz = hz.clamp(1.0, (rate * 0.49).max(1.0));
            self.filter.retune(design(rate, hz, q.max(0.01)));
        }
        self.filter.process(f64::from(x)) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::buffers::gain::db_to_linear;

    const R: f32 = 48_000.0;

    #[test]
    fn an_rms_detector_reads_a_sine_3_db_under_its_peak() {
        let mut detector = Detector::default();
        let mut level = |mode| {
            (0..48_000)
                .map(|i| (core::f32::consts::TAU * 1_000.0 * i as f32 / R).sin())
                .map(|x| detector.next([x, x], mode, 100.0, R))
                .last()
                .unwrap()
        };
        assert!((level(Level::Rms) + 3.01).abs() < 0.1);
        assert!(level(Level::Peak).abs() < 0.1);
    }

    #[test]
    fn a_detector_survives_bad_samples_and_no_channels() {
        for mode in [Level::Peak, Level::Rms] {
            let mut detector = Detector::default();
            for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                detector.next([bad], mode, 10.0, R);
            }
            assert_eq!(detector.next([], mode, 10.0, R), SILENCE_DB);
            assert!(
                (detector.next([1.0], mode, 0.0, R)).abs() < 1e-6,
                "{mode:?}"
            );
        }
    }

    #[test]
    fn a_curve_eases_through_its_knee_both_ways() {
        let curve = GainCurve {
            threshold: -20.0,
            ratio: 3.0,
            knee: 6.0,
        };
        assert_eq!((curve.compress(-23.0), curve.expand(-17.0)), (0.0, 0.0));
        // A quarter of the way up the hard line at the threshold, on it at the edge.
        assert!((curve.expand(-20.0) - 1.5).abs() < 1e-5);
        assert!((curve.expand(-23.0) - 6.0).abs() < 1e-5);
        let gate = GainCurve {
            ratio: f32::INFINITY,
            ..curve
        };
        for level in -120..0 {
            assert!(!gate.expand(level as f32).is_nan(), "{level}");
            assert!(gate.compress(level as f32).is_finite(), "{level}");
        }
    }

    /// Whatever comes, and from whatever lookahead, nothing passes the
    /// ceiling and the gain never jumps.
    #[test]
    fn a_lookahead_is_ready_for_every_peak() {
        for ms in [0.0, 1.0, 5.0] {
            let mut lookahead = Lookahead::default();
            lookahead.activate(1, ms, 0, R);
            let mut seed = 7u32;
            for i in 0..20_000 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let loud = if seed.is_multiple_of(97) { 4.0 } else { 0.3 };
                let mut x = loud * ((seed >> 8) as f32 / 8_388_608.0 - 1.0);
                let over = linear_to_db(x.abs()).max(0.0);
                let reduction = lookahead.next(over, [&mut x]);
                let out = x * db_to_linear(-reduction);
                assert!(out.abs() <= 1.001, "{ms} ms, frame {i}: {out}");
            }
        }
    }

    #[test]
    fn a_lookahead_delays_by_its_latency_and_recovers_from_bad_input() {
        let mut lookahead = Lookahead::default();
        let mut x = 0.5;
        assert_eq!(lookahead.next(3.0, [&mut x]), 3.0, "not activated");
        assert_eq!((x, lookahead.latency()), (0.5, 0));

        lookahead.activate(1, 1.0, 6, R);
        assert_eq!(lookahead.latency(), 54);
        for bad in [f32::NAN, f32::INFINITY, -5.0] {
            assert_eq!(lookahead.next(bad, [&mut 0.0]), 0.0);
        }
        lookahead.reset();
        let out: Vec<f32> = (0..60)
            .map(|i| {
                let (mut left, mut extra) = (i as f32 + 1.0, 1.0);
                lookahead.next(0.0, [&mut left, &mut extra]);
                assert_eq!(extra, 0.0, "a channel it has no room for is silent");
                left
            })
            .collect();
        assert_eq!((out[53], out[54], out[59]), (0.0, 1.0, 6.0));
    }

    #[test]
    fn a_filter_moves_without_a_jump() {
        let mut filter = Highpass::default();
        let mut last = 0.0f32;
        for i in 0..9_600 {
            let x = (core::f32::consts::TAU * 100.0 * i as f32 / R).sin();
            let y = filter.next(x, 80.0 + 0.01 * i as f32, R);
            assert!((y - last).abs() < 0.05, "frame {i}");
            last = y;
        }
        // Past what the rate can hold, it stays stable.
        let mut band = Bandpass::default();
        let out = (0..9_600).map(|_| band.next(1.0, 40_000.0, 0.0, R)).last();
        assert!(out.unwrap().is_finite());
    }
}
