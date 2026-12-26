//! # superb
//!
//! An open-source, permissively licensed (Apache-2.0 OR MIT) Rust SDK for
//! building a digital audio workstation and audio plugins.
//!
//! New here? Start with the
//! [quick start](https://github.com/fantasycorp/superb/blob/main/docs/quick-start.md).
//!
//! The crate is organised so you always know what a call will do:
//!
//! * **Flows** are top-level modules named after everyday tasks:
//!   [`session`], [`track`], [`clip`], [`marker`], [`transport`], [`send`], [`insert`], [`plugin`], [`midi`],
//!   [`record`], [`metronome`], [`export`] and [`devices`]. Each is a set of free functions over a
//!   [`session::Session`] (its memory, undo history, audio and running engine), and every function's docs
//!   end with a "Made of:" list of the primitive calls it performs, so you
//!   can call those yourself when the flow is not quite what you want.
//! * **[`dsp`]** is for writing an instrument ([`dsp::Voice`]) or an effect
//!   ([`dsp::Effect`]) once: for a track in a session, and as a VST3, Audio
//!   Unit and CLAP plugin.
//! * **[`sequence`]** is for writing notes: text patterns that become the
//!   notes of a MIDI clip. It knows no session, and no flow needs it.
//! * **[`primitives`]** are the engine: sample-accurate time, buffers, the
//!   real-time graph, the mixer, MIDI, automation, the memory with undo,
//!   plugin hosting and device / file I/O. They know nothing
//!   about flows.
//!
//! Feature flags: `clap` (CLAP plugin hosting, on by default), `devices`
//! (audio input and output through cpal), `midi-io` (hardware MIDI input
//! through midir), `hardware` (both), `files` (audio file decoding,
//! resampling and bounce helpers), `vst3` (VST3 plugin hosting),
//! `vst3-export`, `au-export` and `clap-export` (a `dsp` processor as a
//! VST3, Audio Unit or CLAP plugin, all through `export_plugin!`),
//! `geometry` (pixel maths for Rust renderers, `state::geometry`),
//! `bridge` (state, events and commands for a React screen,
//! `superb::bridge`), `ui` (React screens in a native window or a plugin
//! editor, `superb::ui`), `ui-render` (the renderer alone) and `ui-wasm`
//! (the renderer on a browser canvas). Without them the SDK draws nothing;
//! any Rust UI can sit over [`state`], which needs no feature. Hardware
//! and codecs are off by default so the crate builds and tests without
//! audio hardware.
//!
//! A memory from nothing to sound, without an audio device:
//!
//! ```
//! use superb::primitives::buffers::PlanarBuffer;
//! use superb::primitives::session::TrackKind;
//! use superb::primitives::{SuperbError, TimePosition};
//! use superb::{clip, session, track, transport};
//!
//! let mut session = session::new()?;   // a scratch folder; session::create names one
//! let lead = track::add(&mut session, "lead", TrackKind::Audio)?;
//!
//! // A clip plays samples you made, an imported file, or notes.
//! let mut tone = PlanarBuffer::new(2, 4_800);
//! tone.fill(0.25);
//! clip::add(&mut session, lead, tone, TimePosition::ZERO)?;   // as long as the audio
//! track::volume(&mut session, lead, -6.0)?;
//!
//! transport::start(&mut session)?;                    // builds the mixer, starts playing
//! let audio = session::steps::render_blocks(&mut session, 4)?;   // renders 4 blocks of 256 frames
//! assert_eq!(audio.frames(), 1_024);
//! assert!(audio.peak() > 0.05);
//! # let _ = std::fs::remove_dir_all(&session.folder);
//! # Ok::<(), SuperbError>(())
//! ```
//!
//! The same thing from the primitives, bypassing the flows entirely:
//!
//! ```
//! use superb::primitives::graph::nodes::SineNode;
//! use superb::primitives::io::Engine;
//! use superb::primitives::mixer::Mixer;
//! use superb::primitives::transport::Transport;
//! use superb::primitives::SampleRate;
//!
//! let mut mixer = Mixer::new(2);
//! let track = mixer.add_track("lead");
//! let osc = mixer.graph_mut().add_node(Box::new(SineNode::new(440.0, 0.5, 2)));
//! mixer.connect_source(osc, track).unwrap();
//! mixer.track_params(track).unwrap().set_volume_db(-6.0);
//!
//! let mut engine = Engine::new(mixer, Transport::new(SampleRate::HZ_48K, 120.0));
//! engine.transport_mut().play();
//! let audio = superb::primitives::io::offline::render(&mut engine, SampleRate::HZ_48K, 256, 48_000).unwrap();
//! assert_eq!(audio.frames(), 48_000);
//! assert!(audio.peak() > 0.1 && audio.peak() < 0.5);
//! ```

#![deny(unsafe_code)]
#![deny(unsafe_op_in_unsafe_fn)]
#![warn(missing_docs)]

#[cfg(feature = "bridge")]
pub mod bridge;
pub mod clip;
pub mod devices;
pub mod dsp;
pub mod export;
pub mod insert;
pub mod marker;
pub mod metronome;
pub mod midi;
pub mod plugin;
pub mod prelude;
pub mod primitives;
pub mod record;
pub mod send;
pub mod sequence;
pub mod session;
pub mod state;
pub mod track;
pub mod transport;
#[cfg(feature = "ui-render")]
pub mod ui;

/// The plugin pages' examples: `export_plugin!` needs an export feature.
#[cfg(all(doctest, feature = "clap-export"))]
mod plugin_page_examples {
    #[doc = include_str!("../docs/plugins/index.md")]
    mod index {}
    #[doc = include_str!("../docs/plugins/sound.md")]
    mod sound {}
}

/// The examples in the Markdown pages, compiled and run as doctests, so a
/// page cannot drift from the API: `cargo test --doc --features hardware,files`.
/// They need every feature because the pages show devices and resampling.
#[cfg(all(doctest, feature = "hardware", feature = "files"))]
mod markdown_examples {
    #[doc = include_str!("../README.md")]
    mod readme {}
    #[doc = include_str!("../docs/quick-start.md")]
    mod quick_start {}
    #[doc = include_str!("../docs/flows.md")]
    mod flows_index {}
    #[doc = include_str!("../docs/flows/session.md")]
    mod session {}
    #[doc = include_str!("../docs/flows/track.md")]
    mod track {}
    #[doc = include_str!("../docs/flows/clip.md")]
    mod clip {}
    #[doc = include_str!("../docs/flows/marker.md")]
    mod marker {}
    #[doc = include_str!("../docs/flows/transport.md")]
    mod transport {}
    #[doc = include_str!("../docs/flows/send.md")]
    mod send {}
    #[doc = include_str!("../docs/flows/insert.md")]
    mod insert {}
    #[doc = include_str!("../docs/flows/plugin.md")]
    mod plugin {}
    #[doc = include_str!("../docs/flows/midi.md")]
    mod midi {}
    #[doc = include_str!("../docs/flows/record.md")]
    mod record {}
    #[doc = include_str!("../docs/flows/metronome.md")]
    mod metronome {}
    #[doc = include_str!("../docs/flows/export.md")]
    mod export {}
    #[doc = include_str!("../docs/flows/devices.md")]
    mod devices {}
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "files")]
    #[test]
    fn files_feature_is_wired_through() {
        use crate::primitives::buffers::PlanarBuffer;
        use crate::primitives::io::files::AudioFile;
        use crate::primitives::SampleRate;

        let _ = crate::primitives::io::FILES_FEATURE;
        let file = AudioFile {
            buffer: PlanarBuffer::new(1, 48),
            sample_rate: SampleRate::HZ_48K,
            bits_per_sample: Some(32),
        };
        let cd = file.resampled_to(SampleRate::CD).unwrap();
        assert_eq!(
            cd.frames(),
            crate::primitives::io::files::resampled_frames(48, SampleRate::HZ_48K, SampleRate::CD)
        );
        assert!(crate::primitives::io::files::decode_bytes(vec![0u8; 64], None).is_err());
    }
}
