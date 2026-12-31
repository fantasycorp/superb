//! Make a plugin: write an instrument, an effect or a note effect once, and
//! export it as a VST3, Audio Unit and CLAP plugin with `export_plugin!`
//! (feature `plugin`, or one of `vst3-export`, `au-export` and
//! `clap-export`; `superb bundle` builds the bundles). It can also play in a
//! Superb session without being exported (`daw::plugins::processor`).
//!
//! `daw::plugins`, with an s, is the other side: loading plugins that are
//! already made.
//!
//! A plugin author writes one [`Voice`]: what a single note sounds like,
//! sample by sample. [`Poly`] plays up to `N` of them at once from note
//! events and parameter changes, and is a [`Processor`], the object-safe
//! trait a host drives block by block. Parameters are [`Param`]s in plain
//! units (Hz, ms, 0..1), numbered by their place in `PARAMS`; a voice reads
//! them all at once with `let [cutoff, release] = p.values();`. The name
//! and id come from the type (`Info::of`) unless the voice says otherwise.
//!
//! [`Saw`], [`Lowpass`] and [`Adsr`] are the oscillator, filter and envelope
//! of a subtractive synth; [`Subtractive`] is one, built in.
//!
//! An effect is an [`Effect`]: a block of audio changed in place.
//! [`Fx`] makes one a [`Processor`], so it exports the same way
//! (`export_plugin!(Fx<MyEffect>)`). Superb's own dynamics, the ones a
//! track's inserts run, are here as effects: [`Compressor`], [`Limiter`],
//! [`Gate`], [`DeEsser`] and [`Leveler`].
//!
//! To write your own dynamics, start from the parts those are made of.
//! [`Detector`] hears a level, [`GainCurve`] says how far to turn it down
//! and [`Ballistics`] how fast. [`Lookahead`] sees a peak coming,
//! [`TruePeakMeter`] hears the ones between samples, [`Highpass`] and
//! [`Bandpass`] choose what the detector listens to, and [`DryWet`] blends
//! the original back in. A compressor is then a few lines:
//!
//! ```
//! use superb::plugin::*;
//!
//! #[derive(Default)]
//! struct Squeeze { detector: Detector, gain: Ballistics }
//!
//! impl Effect for Squeeze {
//!     const PARAMS: &[Param] = &[Param::db("Threshold", -20.0), Param::new("Ratio", 1.0, 20.0, 4.0)];
//!
//!     fn process(&mut self, planes: &mut [&mut [f32]], p: &Params) {
//!         let [threshold, ratio] = p.values();
//!         let curve = GainCurve { threshold, ratio, knee: 6.0 };
//!         for i in 0..planes.first().map_or(0, |plane| plane.len()) {
//!             let level = self.detector.next(planes.iter().map(|plane| plane[i]), Level::Peak, 100.0, p.rate);
//!             let reduction = self.gain.next(curve.compress(level), 10.0, 100.0, p.rate);
//!             let gain = db_to_linear(-reduction);
//!             planes.iter_mut().for_each(|plane| plane[i] *= gain);
//!         }
//!     }
//! }
//!
//! // A full-scale signal settles 15 dB down: 20 over the threshold at 4:1.
//! let mut fx = Fx::<Squeeze>::new();
//! fx.activate(48_000.0, 9_600)?;
//! let mut audio = vec![1.0; 9_600];
//! fx.process(&mut [&mut audio[..]], &[]);
//! assert!((linear_to_db(audio[9_599]) + 15.0).abs() < 0.01);
//! # Ok::<(), superb::audio::SuperbError>(())
//! ```
//!
//! An instrument is a [`Voice`]:
//!
//! ```
//! use superb::plugin::*;
//!
//! #[derive(Default)]
//! struct Sub { osc: Saw, filter: Lowpass, amp: Adsr }
//!
//! impl Voice for Sub {
//!     const PARAMS: &[Param] = &[Param::hz("Cutoff", 1_200.0), Param::ms("Release", 250.0)];
//!
//!     fn next(&mut self, note: &Note, p: &Params) -> Option<f32> {
//!         let [cutoff, release] = p.values();
//!         let saw = self.osc.next(note.hz, p.rate);
//!         let amp = self.amp.next(note.held, 5.0, 0.0, 1.0, release, p.rate)?;
//!         Some(self.filter.next(saw, cutoff, 0.3, p.rate) * amp * note.velocity)
//!     }
//! }
//! assert_eq!(Sub::info().name, "Sub");
//!
//! // Play it: one note for 256 frames, then let go.
//! let mut synth = Poly::<Sub, 8>::new();
//! synth.activate(48_000.0, 512)?;
//! let (mut left, mut right) = (vec![0.0; 256], vec![0.0; 256]);
//! synth.process(&mut [&mut left[..], &mut right[..]], &[Event::note_on(0, 57, 0.8)]);
//! assert!(left.iter().any(|s| s.abs() > 0.05));
//! assert_eq!(synth.voices(), 1);
//! synth.process(&mut [&mut left[..], &mut right[..]], &[Event::note_off(0, 57)]);
//! # Ok::<(), superb::audio::SuperbError>(())
//! ```
//!
//! A plugin that sends notes instead of sound is a [`NoteEffect`], and
//! [`NoteFx`] makes it a [`Processor`]. Its parts: [`HeldNotes`] knows the
//! keys that are down, [`StepClock`] says when the host's next step falls,
//! and [`NoteGate`] ends each note on time. An arpeggiator is all three:
//!
//! ```
//! use superb::plugin::*;
//!
//! #[derive(Default)]
//! struct Arp { held: HeldNotes, clock: StepClock, gate: NoteGate, position: usize }
//!
//! impl NoteEffect for Arp {
//!     fn event(&mut self, event: Event, _: &Params, out: &mut NoteOutput) {
//!         if !self.held.hear(&event) {
//!             out.send(event); // not a key: the mod wheel, pitch bend
//!         }
//!     }
//!
//!     fn process(&mut self, frames: usize, p: &Params, out: &mut NoteOutput) {
//!         for step in self.clock.steps(0.25, frames, p) {
//!             let keys = self.held.sorted();
//!             if !keys.is_empty() {
//!                 let note = keys[self.position % keys.len()];
//!                 self.gate.play(step.frame, note, step.frames * 0.5, out);
//!                 self.position += 1;
//!             }
//!         }
//!         self.gate.run(frames, out);
//!     }
//! }
//!
//! // Two keys, a sixteenth (6000 frames at 120 BPM) apart.
//! let mut arp = NoteFx::<Arp>::new();
//! arp.activate(48_000.0, 8_000)?;
//! let mut notes = NoteOutput::with_capacity(64);
//! notes.start(8_000);
//! let keys = [Event::note_on(0, 64, 0.8), Event::note_on(0, 60, 0.8)];
//! arp.process_notes(&mut [&mut vec![0.0; 8_000][..]], &keys, &mut notes);
//! assert_eq!(
//!     notes.events(),
//!     [Event::note_on(0, 60, 0.8), Event::note_off(3_000, 60), Event::note_on(6_000, 64, 0.8)]
//! );
//! # Ok::<(), superb::audio::SuperbError>(())
//! ```
//!
//! Any [`Processor`] can send notes: answer
//! [`note_output`](Processor::note_output) and write
//! [`process_notes`](Processor::process_notes). The host sees to it that
//! every note sent is ended.
//!
//! Real-time rules: [`Processor::activate`] may allocate; [`Processor::process`]
//! never does, for [`Poly`] and the blocks here.

#[cfg(feature = "au-export")]
#[allow(unsafe_code)]
pub mod au;
mod blocks;
#[cfg(feature = "clap-export")]
#[allow(unsafe_code)]
pub mod clap;
#[cfg(any(
    feature = "vst3-export",
    feature = "au-export",
    feature = "clap-export"
))]
#[allow(unsafe_code)]
pub mod editor;
mod effect;
#[cfg(any(
    feature = "vst3-export",
    feature = "au-export",
    feature = "clap-export"
))]
#[doc(hidden)]
pub mod export;
mod node;
mod note_effect;
mod note_output;
mod note_parts;
mod param;
#[cfg(all(
    feature = "ui",
    any(
        feature = "vst3-export",
        feature = "au-export",
        feature = "clap-export"
    )
))]
#[allow(unsafe_code)]
pub mod react;
#[cfg(any(
    feature = "vst3-export",
    feature = "au-export",
    feature = "clap-export"
))]
mod shared;
mod subtractive;
mod voice;
#[cfg(feature = "vst3-export")]
#[allow(unsafe_code)]
pub mod vst3;
pub mod wire;

pub use crate::audio::analysis::meter::TruePeakMeter;
pub use crate::audio::buffers::gain::{db_to_linear, linear_to_db};
pub use crate::audio::graph::dynamics_parts::{
    Ballistics, Bandpass, Detector, GainCurve, Highpass, Level, Lookahead,
};
#[cfg(all(
    feature = "ui",
    any(
        feature = "vst3-export",
        feature = "au-export",
        feature = "clap-export"
    )
))]
pub use crate::editor_js;
#[cfg(feature = "au-export")]
pub use crate::export_au;
#[cfg(feature = "clap-export")]
pub use crate::export_clap;
#[cfg(any(
    feature = "vst3-export",
    feature = "au-export",
    feature = "clap-export"
))]
pub use crate::export_plugin;
#[cfg(feature = "vst3-export")]
pub use crate::export_vst3;
pub use blocks::{Adsr, DryWet, Lowpass, Saw, Smooth};
pub use effect::{Compressor, DeEsser, Effect, Fx, Gate, Leveler, Limiter, MAX_CHANNELS};
pub use node::{InstrumentControls, InstrumentNode};
pub use note_effect::{NoteEffect, NoteFx};
pub use note_output::NoteOutput;
pub use note_parts::{HeldNotes, NoteGate, Step, StepClock, Steps};
pub use param::{Controllers, Param, Params, Preset, Transport, Unit};
pub use subtractive::{Subtractive, SubtractiveVoice};
pub use voice::{sort_by_frame, Event, Info, Kind, Note, Poly, Processor, Voice};
