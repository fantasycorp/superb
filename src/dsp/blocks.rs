//! An oscillator, a filter and an envelope: the three parts of a
//! subtractive synth voice. Each is a small struct with a `next` that makes
//! one sample; none allocates.

/// A sawtooth oscillator, band-limited with a polynomial step correction
/// at each wrap so high notes do not alias badly.
///
/// ```
/// use superb::dsp::Saw;
///
/// let mut osc = Saw::default();
/// let one_cycle: Vec<f32> = (0..480).map(|_| osc.next(100.0, 48_000.0)).collect();
/// assert!(one_cycle.iter().all(|s| s.abs() <= 1.01));
/// assert!(one_cycle[100] < one_cycle[300]); // rising ramp
/// ```
#[derive(Clone, Debug, Default)]
pub struct Saw {
    phase: f32,
}

impl Saw {
    /// The next sample at `hz`, in -1..1.
    pub fn next(&mut self, hz: f32, rate: f32) -> f32 {
        let step = (hz / rate).clamp(0.0, 0.49);
        let t = self.phase;
        let mut out = 2.0 * t - 1.0;
        // Smooth the jump from +1 to -1 over one step on each side of it.
        if step > 0.0 {
            if t < step {
                let x = t / step;
                out -= 2.0 * x - x * x - 1.0;
            } else if t > 1.0 - step {
                let x = (t - 1.0) / step;
                out -= x * x + 2.0 * x + 1.0;
            }
        }
        self.phase += step;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        }
        out
    }

    /// Starts the next cycle from the beginning.
    pub fn reset(&mut self) {
        self.phase = 0.0;
    }
}

/// A resonant low-pass filter (a two-pole state-variable filter, 12 dB per
/// octave). Resonance is 0..1; near 1 it rings at the cutoff.
///
/// ```
/// use superb::dsp::Lowpass;
///
/// // A 10 kHz square wave through a 200 Hz low-pass comes out much quieter.
/// let mut filter = Lowpass::default();
/// let mut peak = 0.0_f32;
/// for i in 0..4_800 {
///     let x = if (i / 2) % 2 == 0 { 1.0 } else { -1.0 };
///     let y = filter.next(x, 200.0, 0.0, 48_000.0);
///     if i > 2_400 { peak = peak.max(y.abs()); }
/// }
/// assert!(peak < 0.05);
/// ```
#[derive(Clone, Debug, Default)]
pub struct Lowpass {
    s1: f32,
    s2: f32,
    cutoff: f32,
    resonance: f32,
    rate: f32,
    a1: f32,
    a2: f32,
    a3: f32,
}

impl Lowpass {
    /// Filters one sample.
    pub fn next(&mut self, input: f32, cutoff: f32, resonance: f32, rate: f32) -> f32 {
        if cutoff != self.cutoff || resonance != self.resonance || rate != self.rate {
            self.tune(cutoff, resonance, rate);
        }
        let v3 = input - self.s2;
        let v1 = self.a1 * self.s1 + self.a2 * v3;
        let v2 = self.s2 + self.a2 * self.s1 + self.a3 * v3;
        self.s1 = 2.0 * v1 - self.s1;
        self.s2 = 2.0 * v2 - self.s2;
        v2
    }

    fn tune(&mut self, cutoff: f32, resonance: f32, rate: f32) {
        self.cutoff = cutoff;
        self.resonance = resonance;
        self.rate = rate;
        let nyquist_safe = (rate * 0.49).max(20.0);
        let fc = cutoff.clamp(10.0, nyquist_safe);
        let g = (core::f32::consts::PI * fc / rate.max(1.0)).tan();
        // Damping from 2 (no resonance) down to 0.06 (rings, stays stable).
        let k = 2.0 * (1.0 - 0.97 * resonance.clamp(0.0, 1.0));
        self.a1 = 1.0 / (1.0 + g * (g + k));
        self.a2 = g * self.a1;
        self.a3 = g * self.a2;
    }

    /// Clears the filter's memory.
    pub fn reset(&mut self) {
        self.s1 = 0.0;
        self.s2 = 0.0;
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Stage {
    #[default]
    Idle,
    Attack,
    Decay,
    Sustain,
    Release,
    Done,
}

/// An attack-decay-sustain-release envelope driven by a gate.
///
/// `next` returns `None` before the gate first opens and once the release
/// has died away (below -80 dB), which is how a [`Voice`](super::Voice)
/// says it has finished. Attack is linear; decay and release fall by 60 dB
/// over their time.
///
/// ```
/// use superb::dsp::Adsr;
///
/// let mut amp = Adsr::default();
/// assert_eq!(amp.next(false, 1.0, 0.0, 1.0, 1.0, 48_000.0), None); // never opened
/// let opened: Vec<f32> = (0..96).filter_map(|_| amp.next(true, 1.0, 0.0, 1.0, 1.0, 48_000.0)).collect();
/// assert_eq!(*opened.last().unwrap(), 1.0); // 1 ms attack is 48 frames
/// let released = (0..1_000).take_while(|_| amp.next(false, 1.0, 0.0, 1.0, 1.0, 48_000.0).is_some()).count();
/// assert!(released > 40 && released < 100);
/// ```
#[derive(Clone, Debug, Default)]
pub struct Adsr {
    stage: Stage,
    level: f32,
    decay: Fall,
    release: Fall,
}

/// A cached per-sample factor that falls 60 dB over a time.
#[derive(Clone, Debug, Default)]
struct Fall {
    frames: f32,
    factor: f32,
}

impl Fall {
    fn factor(&mut self, frames: f32) -> f32 {
        if frames != self.frames {
            self.frames = frames;
            self.factor = if frames < 1.0 {
                0.0
            } else {
                0.001_f32.powf(1.0 / frames)
            };
        }
        self.factor
    }
}

const SILENT: f32 = 1.0e-4;

impl Adsr {
    /// The next level, 0..1, or `None` when the envelope is closed.
    /// Times are in milliseconds, `sustain` is a level 0..1.
    #[allow(clippy::too_many_arguments)]
    pub fn next(
        &mut self,
        gate: bool,
        attack_ms: f32,
        decay_ms: f32,
        sustain: f32,
        release_ms: f32,
        rate: f32,
    ) -> Option<f32> {
        let frames = |ms: f32| (ms.max(0.0) * rate * 0.001).max(0.0);
        let sustain = sustain.clamp(0.0, 1.0);
        if !gate && matches!(self.stage, Stage::Attack | Stage::Decay | Stage::Sustain) {
            self.stage = Stage::Release;
        }
        match self.stage {
            Stage::Idle => {
                if !gate {
                    return None;
                }
                self.stage = Stage::Attack;
                self.level = 0.0;
                return self.next(gate, attack_ms, decay_ms, sustain, release_ms, rate);
            }
            Stage::Attack => {
                let n = frames(attack_ms);
                self.level = if n < 1.0 { 1.0 } else { self.level + 1.0 / n };
                if self.level >= 1.0 {
                    self.level = 1.0;
                    self.stage = Stage::Decay;
                }
            }
            Stage::Decay => {
                let f = self.decay.factor(frames(decay_ms));
                self.level = sustain + (self.level - sustain) * f;
                if (self.level - sustain).abs() < SILENT {
                    self.level = sustain;
                    self.stage = Stage::Sustain;
                }
            }
            Stage::Sustain => self.level = sustain,
            Stage::Release => {
                let f = self.release.factor(frames(release_ms));
                self.level *= f;
                if self.level < SILENT {
                    self.level = 0.0;
                    self.stage = Stage::Done;
                    return None;
                }
            }
            Stage::Done => return None,
        }
        Some(self.level)
    }

    /// True once the envelope has opened and closed again.
    pub fn is_done(&self) -> bool {
        self.stage == Stage::Done
    }

    /// Back to closed, ready to open again.
    pub fn reset(&mut self) {
        self.stage = Stage::Idle;
        self.level = 0.0;
    }
}

/// Glides a value to its target instead of jumping, so a parameter moved
/// by a host or a knob does not click ("zipper noise"). Feed it the
/// parameter every sample and use what it returns.
///
/// It glides linearly over `ms` milliseconds; a new target starts a new
/// glide from where it is. The first call jumps straight to the target.
///
/// ```
/// use superb::dsp::Smooth;
///
/// let mut gain = Smooth::default();
/// assert_eq!(gain.next(1.0, 10.0, 48_000.0), 1.0);  // the first value is exact
/// let halfway = (0..240).map(|_| gain.next(0.0, 10.0, 48_000.0)).last().unwrap();
/// assert!((halfway - 0.5).abs() < 0.01);             // 5 ms into a 10 ms glide
/// let end = (0..240).map(|_| gain.next(0.0, 10.0, 48_000.0)).last().unwrap();
/// assert_eq!(end, 0.0);
/// ```
#[derive(Clone, Debug, Default)]
pub struct Smooth {
    value: f32,
    target: f32,
    step: f32,
    left: u32,
    started: bool,
}

impl Smooth {
    /// The next value on the way to `target`, gliding over `ms` at `rate`.
    pub fn next(&mut self, target: f32, ms: f32, rate: f32) -> f32 {
        if !self.started || ms <= 0.0 {
            self.started = true;
            self.value = target;
            self.target = target;
            self.left = 0;
            return target;
        }
        if target != self.target {
            let frames = (ms * 0.001 * rate).max(1.0) as u32;
            self.target = target;
            self.step = (target - self.value) / frames as f32;
            self.left = frames;
        }
        if self.left > 0 {
            self.left -= 1;
            self.value = if self.left == 0 {
                self.target
            } else {
                self.value + self.step
            };
        }
        self.value
    }

    /// Where it is now.
    pub fn value(&self) -> f32 {
        self.value
    }

    /// Jumps to `value` with no glide.
    pub fn reset(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.left = 0;
        self.started = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saw_has_the_right_period() {
        let mut osc = Saw::default();
        let s: Vec<f32> = (0..4_800).map(|_| osc.next(1_000.0, 48_000.0)).collect();
        // A falling edge every 48 frames.
        let wraps = s
            .windows(3)
            .filter(|w| w[1] < w[0] - 0.3 && w[2] >= w[1] - 0.3)
            .count();
        assert!((99..=101).contains(&wraps), "{wraps}");
    }

    #[test]
    fn lowpass_passes_low_and_resonance_boosts_the_cutoff() {
        let tone = |hz: f32, res: f32| {
            let mut f = Lowpass::default();
            let mut peak = 0.0_f32;
            for i in 0..9_600 {
                let x = (2.0 * core::f32::consts::PI * hz * i as f32 / 48_000.0).sin();
                let y = f.next(x, 1_000.0, res, 48_000.0);
                if i > 4_800 {
                    peak = peak.max(y.abs());
                }
            }
            peak
        };
        assert!(tone(100.0, 0.0) > 0.95);
        assert!(tone(8_000.0, 0.0) < 0.05);
        assert!(tone(1_000.0, 0.9) > 2.0 * tone(1_000.0, 0.0));
    }

    #[test]
    fn adsr_decays_to_sustain_and_zero_release_ends_at_once() {
        let mut e = Adsr::default();
        let mut last = 0.0;
        for _ in 0..48_000 {
            last = e.next(true, 0.0, 10.0, 0.5, 0.0, 48_000.0).unwrap();
        }
        assert_eq!(last, 0.5);
        assert_eq!(e.next(false, 0.0, 10.0, 0.5, 0.0, 48_000.0), None);
        assert!(e.is_done());
        e.reset();
        assert_eq!(e.next(true, 0.0, 0.0, 1.0, 0.0, 48_000.0), Some(1.0));
    }
}
