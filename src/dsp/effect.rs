//! Effects in the kit: write an [`Effect`] once, a block of audio in and
//! out, and [`Fx`] makes it a [`Processor`] a host drives, so the same
//! code runs in Superb and, through `export_plugin!(Fx<YourEffect>)`, as a
//! VST3, Audio Unit and CLAP effect in any DAW.
//!
//! Superb's built-in dynamics are here too: [`Compressor`], [`Limiter`],
//! [`Gate`], [`DeEsser`] and [`Leveler`] run the very nodes a track's
//! inserts run (`primitives::graph::dynamics`), with the same parameters,
//! ranges and defaults, so one algorithm serves both.
//!
//! ```
//! use superb::dsp::*;
//!
//! #[derive(Default)]
//! struct Drive;
//!
//! impl Effect for Drive {
//!     const PARAMS: &[Param] = &[Param::db("Drive", 12.0).range(0.0, 36.0)];
//!
//!     fn process(&mut self, planes: &mut [&mut [f32]], p: &Params) {
//!         let [drive] = p.values();
//!         let gain = 10f32.powf(drive / 20.0);
//!         for plane in planes.iter_mut() {
//!             for x in plane.iter_mut() {
//!                 *x = (*x * gain).tanh();
//!             }
//!         }
//!     }
//! }
//! assert_eq!(Fx::<Drive>::new().info().kind, Kind::Effect);
//!
//! let mut fx = Fx::<Drive>::new();
//! fx.activate(48_000.0, 256)?;
//! let (mut left, mut right) = (vec![0.5; 64], vec![-0.5; 64]);
//! fx.process(&mut [&mut left[..], &mut right[..]], &[Event::param(32, 0, 0.0)]);
//! assert!(left[0] > 0.9 && (left[40] - 0.5f32.tanh()).abs() < 1e-6);
//!
//! // A built-in: the compressor a track's insert runs.
//! let mut comp = Fx::<Compressor>::new();
//! comp.activate(48_000.0, 256)?;
//! comp.process(&mut [&mut left[..], &mut right[..]], &[]);
//! # Ok::<(), superb::primitives::SuperbError>(())
//! ```
//!
//! Real-time rules: [`Effect::activate`] may allocate;
//! [`Effect::process`] must not, and the built-ins do not.

use std::sync::Arc;

use crate::dsp::param::{check, Param, Params, Preset, Transport, Unit};
use crate::dsp::voice::{Event, Info, Kind, Processor};
use crate::primitives::buffers::PlanarBuffer;
use crate::primitives::graph::dynamics as dynamics_nodes;
use crate::primitives::graph::{BlockTime, Node, ProcessContext, ProcessStatus};
use crate::primitives::midi::MidiEventBuffer;
use crate::primitives::{Result, SampleRate, SuperbError};

/// An audio effect, block by block. Write this; [`Fx`] does the rest
/// (parameter changes at their frames, the [`Processor`] a host drives).
pub trait Effect: Default + Send + 'static {
    /// The parameters, read back in this order with `p.values()`. None by
    /// default.
    const PARAMS: &'static [Param] = &[];

    /// Presets the plugin ships with. None by default.
    const PRESETS: &'static [Preset] = &[];

    /// Takes a stereo side-chain input (a compressor keyed by a kick drum):
    /// hosts then offer one, and [`process_sidechain`](Effect::process_sidechain)
    /// receives it. Off by default.
    const SIDECHAIN: bool = false;

    /// Values the editor can show as meters, by name: a compressor's gain
    /// reduction. The output level is always there and needs no name here.
    /// None by default.
    ///
    /// In the editor, `<Meter meter={meters.reduction} max={20} />` draws one.
    ///
    /// ```
    /// use superb::dsp::*;
    ///
    /// #[derive(Default)]
    /// struct Squeeze { gain: Ballistics }
    ///
    /// impl Effect for Squeeze {
    ///     const METERS: &[&str] = &["reduction"];
    ///
    ///     fn process(&mut self, planes: &mut [&mut [f32]], p: &Params) {
    ///         for _ in 0..planes[0].len() {
    ///             self.gain.next(6.0, 0.0, 100.0, p.rate);  // 6 dB off, always
    ///         }
    ///     }
    ///     fn meter(&self, _index: usize) -> f32 {
    ///         self.gain.value()
    ///     }
    /// }
    ///
    /// let mut fx = Fx::<Squeeze>::new();
    /// fx.activate(48_000.0, 64)?;
    /// fx.process(&mut [&mut [0.5; 64][..]], &[]);
    /// assert_eq!((fx.meters(), fx.meter(0)), (&["reduction"][..], 6.0));
    /// # Ok::<(), superb::primitives::SuperbError>(())
    /// ```
    const METERS: &'static [&'static str] = &[];

    /// Name, stable id, vendor, kind [`Kind::Effect`]. By default named
    /// after the type ([`Info::of`]).
    fn info() -> Info {
        Info::of::<Self>().kind(Kind::Effect)
    }

    /// Prepares for a sample rate and a largest block. May allocate.
    fn activate(&mut self, _rate: f32, _max_frames: usize) {}

    /// Forgets what it was holding (filter state, envelopes).
    fn reset(&mut self) {}

    /// How many frames late its output is (a lookahead).
    fn latency(&self) -> u32 {
        0
    }

    /// How many frames it keeps sounding after its input goes silent (a
    /// delay's or reverb's tail); `u32::MAX` for forever.
    fn tail(&self) -> u32 {
        0
    }

    /// Where meter `index` of [`METERS`](Effect::METERS) is now. Read after
    /// each block, on the audio thread: must not allocate.
    fn meter(&self, index: usize) -> f32 {
        let _ = index;
        0.0
    }

    /// Changes `planes` in place: one plane a channel, every one the same
    /// length, the parameters at their values for this stretch of frames.
    /// Never allocates, locks or blocks.
    fn process(&mut self, planes: &mut [&mut [f32]], p: &Params);

    /// [`process`](Effect::process) with the side-chain input for the same
    /// frames (silence when the host connects none). Only called when
    /// [`SIDECHAIN`](Effect::SIDECHAIN) is true; by default it ignores
    /// `side`.
    fn process_sidechain(&mut self, planes: &mut [&mut [f32]], side: &[&[f32]], p: &Params) {
        let _ = side;
        self.process(planes, p);
    }
}

/// Most channels [`Fx`] hands an effect at once.
pub const MAX_CHANNELS: usize = 8;

/// An [`Effect`] as a [`Processor`]: applies parameter changes at their
/// frames by splitting the block there, and hands the effect each stretch.
pub struct Fx<E: Effect> {
    effect: E,
    params: Params,
    /// The side-chain input of the next block, when the effect takes one.
    side: [Vec<f32>; 2],
    side_frames: usize,
}

impl<E: Effect> Default for Fx<E> {
    fn default() -> Self {
        Self::new()
    }
}

impl<E: Effect> Fx<E> {
    /// The effect with every parameter at its default, at 48 kHz until
    /// [`Processor::activate`].
    pub fn new() -> Self {
        Self {
            effect: E::default(),
            params: Params::new(E::PARAMS, 48_000.0),
            side: [Vec::new(), Vec::new()],
            side_frames: 0,
        }
    }

    /// Copies the side-chain input into buffers made in `activate`, so it
    /// never allocates; frames past those buffers are dropped.
    fn copy_side(&mut self, planes: &[&[f32]]) {
        if !E::SIDECHAIN || self.side[0].is_empty() {
            return;
        }
        let frames = planes.first().map_or(0, |p| p.len());
        self.side_frames = frames.min(self.side[0].len());
        for (c, buffer) in self.side.iter_mut().enumerate() {
            let n = self.side_frames;
            match planes.get(c).or(planes.first()) {
                Some(src) => buffer[..n].copy_from_slice(&src[..n.min(src.len())]),
                None => buffer[..n].fill(0.0),
            }
        }
    }

    /// The effect.
    pub fn effect(&self) -> &E {
        &self.effect
    }

    /// The parameter values the effect sees.
    pub fn values(&self) -> &Params {
        &self.params
    }

    fn apply(&mut self, event: &Event) {
        match *event {
            Event::Param { id, value, .. } => {
                self.set_param(id, value);
            }
            Event::Controller {
                channel,
                number,
                value,
                ..
            } => self.params.midi.set_cc(channel, number, value),
            Event::PitchBend { channel, value, .. } => self.params.midi.set_bend(channel, value),
            Event::Pressure {
                channel,
                pitch: None,
                value,
                ..
            } => self.params.midi.set_pressure(channel, value),
            _ => {}
        }
    }

    fn run(&mut self, outputs: &mut [&mut [f32]], from: usize, to: usize) {
        if to <= from {
            return;
        }
        let mut parts: [&mut [f32]; MAX_CHANNELS] = Default::default();
        let mut n = 0;
        for (part, plane) in parts.iter_mut().zip(outputs.iter_mut()) {
            if let Some(stretch) = plane.get_mut(from..to) {
                *part = stretch;
                n += 1;
            }
        }
        if E::SIDECHAIN {
            let end = to.min(self.side[0].len());
            let start = from.min(end);
            let [l, r] = &self.side;
            let side: [&[f32]; 2] = [&l[start..end], &r[start..end]];
            self.effect
                .process_sidechain(&mut parts[..n], &side, &self.params);
        } else {
            self.effect.process(&mut parts[..n], &self.params);
        }
    }
}

impl<E: Effect> Processor for Fx<E> {
    fn info(&self) -> Info {
        E::info()
    }

    fn params(&self) -> &'static [Param] {
        E::PARAMS
    }

    fn activate(&mut self, rate: f32, max_frames: usize) -> Result<()> {
        check(E::PARAMS)?;
        if rate.is_nan() || rate <= 0.0 {
            return Err(SuperbError::InvalidArgument {
                what: "the sample rate must be above 0",
            });
        }
        self.params.rate = rate;
        if E::SIDECHAIN {
            self.side = [vec![0.0; max_frames], vec![0.0; max_frames]];
            self.side_frames = 0;
        }
        self.effect.activate(rate, max_frames);
        self.effect.reset();
        Ok(())
    }

    fn reset(&mut self) {
        self.effect.reset();
    }

    fn param(&self, id: u32) -> Option<f32> {
        self.params.get(id)
    }

    fn set_param(&mut self, id: u32, value: f32) -> bool {
        match E::PARAMS.get(id as usize) {
            Some(spec) => self.params.set(id, spec.clamp(value)),
            None => false,
        }
    }

    fn latency(&self) -> u32 {
        self.effect.latency()
    }

    fn tail(&self) -> u32 {
        self.effect.tail()
    }

    fn transport(&mut self, now: Transport) {
        self.params.transport = now;
    }

    fn presets(&self) -> &'static [Preset] {
        E::PRESETS
    }

    fn meters(&self) -> &'static [&'static str] {
        E::METERS
    }

    fn meter(&self, index: usize) -> f32 {
        self.effect.meter(index)
    }

    fn sidechain(&self) -> bool {
        E::SIDECHAIN
    }

    fn side_input(&mut self, planes: &[&[f32]]) {
        self.copy_side(planes);
    }

    fn process(&mut self, outputs: &mut [&mut [f32]], events: &[Event]) {
        let frames = outputs.first().map_or(0, |o| o.len());
        if E::SIDECHAIN {
            // No side-chain input handed over for these frames: silence.
            let n = frames.min(self.side[0].len());
            let from = self.side_frames.min(n);
            for buffer in self.side.iter_mut() {
                buffer[from..n].fill(0.0);
            }
        }
        let mut at = 0;
        let mut next = 0;
        while at < frames {
            while let Some(event) = events.get(next) {
                if event.frame() as usize > at {
                    break;
                }
                self.apply(event);
                next += 1;
            }
            let to = events
                .get(next)
                .map_or(frames, |e| (e.frame() as usize).min(frames));
            self.run(outputs, at, to);
            at = to;
        }
        // Events past the block's end land at its end.
        for event in events.get(next..).unwrap_or(&[]) {
            self.apply(event);
        }
        self.side_frames = 0;
    }
}

// ----------------------------------------------------------------------------
// The built-ins: the insert chain's dynamics nodes, driven as effects.

/// Runs a stereo dynamics node over planes, in chunks of its capacity.
struct Core<N> {
    node: N,
    input: PlanarBuffer,
    output: PlanarBuffer,
    midi: MidiEventBuffer,
    rate: SampleRate,
}

impl<N: Node> Core<N> {
    fn new(node: N) -> Self {
        Core {
            node,
            input: PlanarBuffer::new(2, 0),
            output: PlanarBuffer::new(2, 0),
            midi: MidiEventBuffer::with_capacity(0),
            rate: SampleRate::HZ_48K,
        }
    }

    fn activate(&mut self, rate: f32, max_frames: usize) {
        self.rate = SampleRate::new(rate.round() as u32).unwrap_or(SampleRate::HZ_48K);
        let frames = max_frames.max(1);
        self.input = PlanarBuffer::new(2, frames);
        self.output = PlanarBuffer::new(2, frames);
        self.node.prepare(self.rate, frames);
    }

    fn run(&mut self, planes: &mut [&mut [f32]]) {
        let (Some(frames), room) = (planes.first().map(|p| p.len()), self.input.capacity()) else {
            return;
        };
        if room == 0 {
            return;
        }
        let last = planes.len() - 1;
        let mut at = 0;
        while at < frames {
            let n = (frames - at).min(room);
            if self.input.set_frames(n).is_err() || self.output.set_frames(n).is_err() {
                return;
            }
            for c in 0..2 {
                self.input
                    .channel_mut(c)
                    .copy_from_slice(&planes[c.min(last)][at..at + n]);
            }
            let ctx = ProcessContext {
                sample_rate: self.rate,
                frames: n,
                time: BlockTime::free_running(),
                midi: &self.midi,
                input_is_silent: false,
                input: None,
            };
            let status = self.node.process(&ctx, &self.input, &mut self.output);
            for (c, plane) in planes.iter_mut().enumerate() {
                let out = &mut plane[at..at + n];
                match status {
                    ProcessStatus::Silent => out.fill(0.0),
                    ProcessStatus::Normal => out.copy_from_slice(self.output.channel(c.min(1))),
                }
            }
            at += n;
        }
    }
}

macro_rules! built_in {
    (
        $(#[$doc:meta])*
        $name:ident, $node:ident, $params:ident, $id:literal, ($($arg:expr),*),
        [$($spec:expr),* $(,)?],
        |$p:ident, $v:ident| $set:block
    ) => {
        $(#[$doc])*
        pub struct $name {
            params: Arc<dynamics_nodes::$params>,
            core: Core<dynamics_nodes::$node>,
        }

        impl Default for $name {
            fn default() -> Self {
                let params = Arc::new(dynamics_nodes::$params::new($($arg),*));
                let core = Core::new(dynamics_nodes::$node::new(2, Arc::clone(&params)));
                $name { params, core }
            }
        }

        impl $name {
            /// How much it is turning the level down (or, for the
            /// leveler, up) now, in dB.
            pub fn reduction_db(&self) -> f32 {
                built_in!(@meter self.params, $name)
            }
        }

        impl Effect for $name {
            const PARAMS: &'static [Param] = &[$($spec),*];
            const METERS: &'static [&'static str] = &[built_in!(@name $name)];

            fn meter(&self, _index: usize) -> f32 {
                self.reduction_db()
            }

            fn info() -> Info {
                Info::effect(stringify!($name), $id)
            }

            fn activate(&mut self, rate: f32, max_frames: usize) {
                self.core.activate(rate, max_frames);
            }

            fn reset(&mut self) {
                self.core.node.reset();
            }

            fn latency(&self) -> u32 {
                self.core.node.latency_frames() as u32
            }

            fn process(&mut self, planes: &mut [&mut [f32]], $p: &Params) {
                let $v = &self.params;
                $set
                self.core.run(planes);
            }
        }
    };
    (@name Leveler) => { "gain" };
    (@name $other:ident) => { "reduction" };
    (@meter $p:expr, Leveler) => { $p.gain_db() };
    (@meter $p:expr, $other:ident) => { $p.reduction_db() };
}

const fn db(name: &'static str, default: f32, min: f32, max: f32) -> Param {
    Param::db(name, default).range(min, max)
}

const fn ms(name: &'static str, default: f32, min: f32, max: f32) -> Param {
    Param::ms(name, default).range(min, max)
}

const fn plain(name: &'static str, default: f32, min: f32, max: f32) -> Param {
    Param::new(name, min, max, default).with_unit(Unit::None)
}

built_in!(
    /// The insert chain's compressor (`Effect::Compressor`): threshold,
    /// ratio, attack, release, knee and makeup.
    Compressor,
    Compressor,
    CompressorParams,
    "dev.superb.compressor",
    (-18.0, 4.0),
    [
        db("Threshold", -18.0, -80.0, 0.0),
        plain("Ratio", 4.0, 1.0, 20.0),
        ms("Attack", 10.0, 0.1, 200.0),
        ms("Release", 100.0, 5.0, 2_000.0),
        db("Knee", 6.0, 0.0, 24.0),
        db("Makeup", 0.0, 0.0, 24.0),
    ],
    |p, v| {
        let [threshold, ratio, attack, release, knee, makeup] = p.values();
        v.set_threshold_db(threshold);
        v.set_ratio(ratio);
        v.set_attack_ms(attack);
        v.set_release_ms(release);
        v.set_knee_db(knee);
        v.set_makeup_db(makeup);
    }
);

built_in!(
    /// The insert chain's true-peak limiter with lookahead
    /// (`Effect::Limiter`): ceiling and release. Reports its lookahead as
    /// latency.
    Limiter,
    Limiter,
    LimiterParams,
    "dev.superb.limiter",
    (-1.0),
    [
        db("Ceiling", -1.0, -24.0, 0.0),
        ms("Release", 50.0, 5.0, 2_000.0)
    ],
    |p, v| {
        let [ceiling, release] = p.values();
        v.set_ceiling_db(ceiling);
        v.set_release_ms(release);
    }
);

built_in!(
    /// The insert chain's gate (`Effect::Gate`): threshold, ratio (20 is a
    /// gate, less an expander), attack, hold, release and range.
    Gate,
    Gate,
    GateParams,
    "dev.superb.gate",
    (-40.0),
    [
        db("Threshold", -40.0, -80.0, 0.0),
        plain("Ratio", 20.0, 1.0, 20.0),
        ms("Attack", 1.0, 0.1, 200.0),
        ms("Hold", 50.0, 0.0, 1_000.0),
        ms("Release", 100.0, 5.0, 2_000.0),
        db("Range", 80.0, 0.0, 80.0),
    ],
    |p, v| {
        let [threshold, ratio, attack, hold, release, range] = p.values();
        v.set_threshold_db(threshold);
        v.set_ratio(ratio);
        v.set_attack_ms(attack);
        v.set_hold_ms(hold);
        v.set_release_ms(release);
        v.set_range_db(range);
    }
);

built_in!(
    /// The insert chain's de-esser (`Effect::DeEsser`): frequency,
    /// threshold and ratio.
    DeEsser,
    DeEsser,
    DeEsserParams,
    "dev.superb.deesser",
    (6_000.0, -20.0),
    [
        Param::hz("Frequency", 6_000.0).range(2_000.0, 16_000.0),
        db("Threshold", -20.0, -80.0, 0.0),
        plain("Ratio", 4.0, 1.0, 20.0),
    ],
    |p, v| {
        let [frequency, threshold, ratio] = p.values();
        v.set_frequency_hz(frequency);
        v.set_threshold_db(threshold);
        v.set_ratio(ratio);
    }
);

built_in!(
    /// The insert chain's leveler (`Effect::Leveler`): target, range,
    /// speed (dB a second) and floor.
    Leveler,
    Leveler,
    LevelerParams,
    "dev.superb.leveler",
    (-18.0),
    [
        db("Target", -18.0, -40.0, 0.0),
        db("Range", 12.0, 0.0, 80.0),
        plain("Speed", 3.0, 0.5, 20.0),
        db("Floor", -50.0, -90.0, -20.0),
    ],
    |p, v| {
        let [target, range, speed, floor] = p.values();
        v.set_target_db(target);
        v.set_range_db(range);
        v.set_speed_db_per_s(speed);
        v.set_floor_db(floor);
    }
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::realtime::assert_no_alloc;
    use crate::primitives::session::{Effect as InsertEffect, EffectParam};

    #[derive(Default)]
    struct Gain;

    impl Effect for Gain {
        const PARAMS: &'static [Param] = &[plain("Gain", 1.0, 0.0, 2.0)];

        fn process(&mut self, planes: &mut [&mut [f32]], p: &Params) {
            let [gain] = p.values();
            for plane in planes.iter_mut() {
                for x in plane.iter_mut() {
                    *x *= gain;
                }
            }
        }
    }

    #[test]
    fn parameters_change_on_their_frame() {
        let mut fx = Fx::<Gain>::new();
        fx.activate(48_000.0, 64).unwrap();
        let (mut l, mut r) = (vec![1.0; 8], vec![1.0; 8]);
        let events = [Event::param(3, 0, 0.5), Event::param(6, 0, 9.0)];
        assert_no_alloc(|| fx.process(&mut [&mut l[..], &mut r[..]], &events));
        assert_eq!(l, [1.0, 1.0, 1.0, 0.5, 0.5, 0.5, 2.0, 2.0], "clamped to 2");
        assert_eq!(l, r);
        assert_eq!(fx.param(0), Some(2.0));
        assert_eq!(fx.info().kind, Kind::Effect);
        assert_eq!(fx.info().name, "Gain");
    }

    /// The kit's built-ins are the insert chain's: same parameters, ranges
    /// and defaults, same sound.
    #[test]
    fn built_ins_match_the_inserts() {
        fn same<E: Effect>(effect: InsertEffect) {
            let names: Vec<_> = effect.params().iter().map(|p| p.name()).collect();
            let specs: Vec<_> = E::PARAMS.iter().map(|p| p.name).collect();
            assert_eq!(names.len(), specs.len(), "{effect:?}");
            for (spec, param) in E::PARAMS.iter().zip(effect.params()) {
                let (range, _) = param.range();
                assert_eq!(
                    (spec.min, spec.max),
                    (*range.start(), *range.end()),
                    "{effect:?} {param:?}"
                );
                assert!(
                    spec.name.eq_ignore_ascii_case(param.name()),
                    "{} / {}",
                    spec.name,
                    param.name()
                );
            }
            assert_eq!(E::info().kind, Kind::Effect);
        }
        same::<Compressor>(InsertEffect::Compressor);
        same::<Limiter>(InsertEffect::Limiter);
        same::<Gate>(InsertEffect::Gate);
        same::<DeEsser>(InsertEffect::DeEsser);
        same::<Leveler>(InsertEffect::Leveler);
        let _ = EffectParam::Threshold;
    }

    #[test]
    fn the_compressor_sounds_like_the_insert_node() {
        // -8 dBFS into a hard 4:1 knee at -20 dB with an instant attack: 9 dB off.
        let mut fx = Fx::<Compressor>::new();
        fx.set_param(0, -20.0);
        fx.set_param(2, 0.1);
        fx.set_param(4, 0.0);
        fx.activate(48_000.0, 16).unwrap();
        let level = 10f32.powf(-8.0 / 20.0);
        let (mut l, mut r) = (vec![level; 40], vec![level; 40]);
        assert_no_alloc(|| fx.process(&mut [&mut l[..], &mut r[..]], &[]));
        let expected = level * 10f32.powf(-9.0 / 20.0);
        assert!((l[39] - expected).abs() < 1e-3, "{} vs {expected}", l[39]);
        assert!((fx.effect().reduction_db() - 9.0).abs() < 0.1);
        let mut lim = Fx::<Limiter>::new();
        lim.activate(48_000.0, 64).unwrap();
        assert!(lim.latency() > 0, "the lookahead is latency");
    }

    /// Output is the side chain.
    #[derive(Default)]
    struct Key;
    impl Effect for Key {
        const SIDECHAIN: bool = true;
        fn process(&mut self, _: &mut [&mut [f32]], _: &Params) {}
        fn process_sidechain(&mut self, planes: &mut [&mut [f32]], side: &[&[f32]], _: &Params) {
            for (plane, side) in planes.iter_mut().zip(side) {
                plane.copy_from_slice(side);
            }
        }
    }

    #[test]
    fn a_sidechain_reaches_the_effect_and_is_silence_when_absent() {
        let mut fx = Fx::<Key>::new();
        fx.activate(48_000.0, 8).unwrap();
        assert!(fx.sidechain());
        let (mut l, mut r) = (vec![0.0; 4], vec![0.0; 4]);
        fx.side_input(&[&[1.0, 2.0, 3.0, 4.0], &[5.0; 4]]);
        crate::primitives::realtime::assert_no_alloc(|| {
            fx.process(&mut [&mut l[..], &mut r[..]], &[Event::param(2, 0, 0.0)]);
        });
        assert_eq!(
            (l.clone(), r.clone()),
            (vec![1.0, 2.0, 3.0, 4.0], vec![5.0; 4])
        );
        fx.process(&mut [&mut l[..], &mut r[..]], &[]);
        assert_eq!(l, vec![0.0; 4], "no side chain handed over: silence");
        assert!(!Fx::<Gain>::new().sidechain());
    }
}
