//! Building blocks for writing an instrument once and playing it anywhere:
//! as a track's instrument in a Superb session, or exported as a VST3
//! plugin with `export_vst3!` (feature `vst3-export`; the `dsp::vst3`
//! module).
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
//! (`export_vst3!(Fx<MyEffect>)`). Superb's own dynamics, the ones a
//! track's inserts run, are here as effects: [`Compressor`], [`Limiter`],
//! [`Gate`], [`DeEsser`] and [`Leveler`].
//!
//! ```
//! use superb::dsp::*;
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
//! # Ok::<(), superb::primitives::SuperbError>(())
//! ```
//!
//! Real-time rules: [`Processor::activate`] may allocate; [`Processor::process`]
//! never does, for [`Poly`] and the blocks here.

#[cfg(feature = "au-export")]
#[allow(unsafe_code)]
pub mod au;
mod blocks;
#[cfg(any(feature = "vst3-export", feature = "au-export"))]
#[allow(unsafe_code)]
pub mod editor;
mod effect;
mod node;
mod param;
mod subtractive;
mod voice;
#[cfg(feature = "vst3-export")]
#[allow(unsafe_code)]
pub mod vst3;

#[cfg(feature = "au-export")]
pub use crate::export_au;
#[cfg(feature = "vst3-export")]
pub use crate::export_vst3;
pub use blocks::{Adsr, Lowpass, Saw};
pub use effect::{Compressor, DeEsser, Effect, Fx, Gate, Leveler, Limiter, MAX_CHANNELS};
pub use node::{InstrumentControls, InstrumentNode};
pub use param::{Param, Params, Unit};
pub use subtractive::{Subtractive, SubtractiveVoice};
pub use voice::{Event, Info, Kind, Note, Poly, Processor, Voice};
