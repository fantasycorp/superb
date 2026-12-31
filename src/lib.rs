//! # superb
//!
//! An open-source, permissively licensed (Apache-2.0 OR MIT) Rust SDK for
//! making audio plugins and building a digital audio workstation.
//!
//! New here? Start with the
//! [quick start](https://github.com/fantasycorp/superb/blob/main/docs/quick-start.md).
//!
//! Four modules, each with one job:
//!
//! * **[`plugin`]** makes a plugin: write an instrument
//!   ([`plugin::Voice`]), an effect ([`plugin::Effect`]) or a note effect
//!   ([`plugin::NoteEffect`]) once, and `export_plugin!` makes it a VST3,
//!   Audio Unit and CLAP plugin.
//! * **`daw`** (feature `daw`) builds a DAW, or any program that plays,
//!   records or mixes: a session with tracks, clips, sends, inserts, undo
//!   and files. `daw::plugins` loads other people's plugins; `plugin`
//!   makes your own.
//! * **[`audio`]** is the engine under both: sample-accurate time, buffers,
//!   the real-time graph, MIDI, the transport, analysis, and device and
//!   file I/O.
//! * **`ui`** (feature `ui-render` or `ui`) draws React screens natively,
//!   for a plugin's editor or a DAW's window.
//!
//! `daw` uses `plugin`, `ui` and `audio`; `plugin` uses `ui` and `audio`;
//! neither `plugin`, `ui` nor `audio` knows about `daw`. A plugin crate
//! never compiles the DAW.
//!
//! ## Features
//!
//! None is on by default. Start with the one for what you are making:
//!
//! | feature | turns on |
//! |---|---|
//! | `plugin` | plugin export: `vst3-export`, `au-export` and `clap-export`, all through `export_plugin!` |
//! | `daw` | the `daw` module, CLAP hosting included |
//!
//! Then add what it needs:
//!
//! | feature | turns on |
//! |---|---|
//! | `devices` | audio input and output (cpal) |
//! | `midi-io` | hardware MIDI input (midir) |
//! | `hardware` | `devices` and `midi-io` |
//! | `files` | audio file decoding, resampling and bounce helpers |
//! | `vst3` | VST3 hosting in the DAW |
//! | `bridge` | `daw::bridge`: the session's state, events and commands for a React screen |
//! | `geometry` | `daw::state::geometry`: pixel maths for a screen drawn in Rust |
//! | `ui` | React screens in a native window or a plugin's editor |
//! | `ui-render` | the renderer alone, no window |
//! | `ui-wasm` | the renderer on a browser canvas |
//!
//! Hardware and codecs are off so the crate builds and tests without audio
//! hardware.
//!
//! ## An effect
//!
//! ```
//! use superb::plugin::*;
//!
//! #[derive(Default)]
//! struct Drive;
//!
//! impl Effect for Drive {
//!     const PARAMS: &[Param] = &[Param::db("Drive", 12.0)];
//!
//!     fn process(&mut self, planes: &mut [&mut [f32]], p: &Params) {
//!         let [drive] = p.values();
//!         let gain = db_to_linear(drive);
//!         planes.iter_mut().flat_map(|plane| plane.iter_mut()).for_each(|x| *x = (*x * gain).tanh());
//!     }
//! }
//!
//! let mut fx = Fx::<Drive>::new();   // export_plugin!(Fx<Drive>) ships it
//! fx.activate(48_000.0, 4)?;
//! let mut audio = [0.5; 4];
//! fx.process(&mut [&mut audio[..]], &[]);
//! assert!(audio[3] > 0.9);
//! # Ok::<(), superb::audio::SuperbError>(())
//! ```
//!
//! ## A session
//!
//! ```
//! # #[cfg(feature = "daw")] {
//! use superb::daw::*;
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
//! # }
//! # Ok::<(), superb::audio::SuperbError>(())
//! ```
//!
//! ## The engine alone
//!
//! ```
//! use superb::audio::graph::nodes::SineNode;
//! use superb::audio::graph::{AudioGraph, BlockTime};
//! use superb::audio::midi::MidiEventBuffer;
//! use superb::audio::SampleRate;
//!
//! let mut graph = AudioGraph::new();
//! let osc = graph.add_node(Box::new(SineNode::new(440.0, 0.5, 2)));
//! graph.set_output(osc)?;
//! graph.prepare(SampleRate::HZ_48K, 256)?;
//! graph.process(BlockTime::free_running(), 256, &MidiEventBuffer::with_capacity(0), None)?;
//! assert!(graph.output().peak() > 0.4);
//! # Ok::<(), superb::audio::SuperbError>(())
//! ```

#![deny(unsafe_code)]
#![deny(unsafe_op_in_unsafe_fn)]
#![warn(missing_docs)]

pub mod audio;
#[cfg(feature = "daw")]
pub mod daw;
pub mod plugin;
#[cfg(feature = "ui-render")]
pub mod ui;

/// The plugin pages' examples: `export_plugin!` needs an export feature, and
/// one of them puts what you wrote on a session's track.
#[cfg(all(doctest, feature = "clap-export", feature = "daw"))]
mod plugin_page_examples {
    #[doc = include_str!("../docs/plugin/index.md")]
    mod index {}
    #[doc = include_str!("../docs/plugin/sound.md")]
    mod sound {}
}

/// The examples in the Markdown pages, compiled and run as doctests, so a
/// page cannot drift from the API: `cargo test --doc --features daw,plugin,hardware,files`.
/// They need all of these because the pages show devices, resampling and
/// `export_plugin!`.
#[cfg(all(
    doctest,
    feature = "daw",
    feature = "plugin",
    feature = "hardware",
    feature = "files"
))]
mod markdown_examples {
    #[doc = include_str!("../README.md")]
    mod readme {}
    #[doc = include_str!("../docs/quick-start.md")]
    mod quick_start {}
    #[doc = include_str!("../docs/daw/index.md")]
    mod daw_index {}
    #[doc = include_str!("../docs/daw/session.md")]
    mod session {}
    #[doc = include_str!("../docs/daw/track.md")]
    mod track {}
    #[doc = include_str!("../docs/daw/clip.md")]
    mod clip {}
    #[doc = include_str!("../docs/daw/marker.md")]
    mod marker {}
    #[doc = include_str!("../docs/daw/transport.md")]
    mod transport {}
    #[doc = include_str!("../docs/daw/send.md")]
    mod send {}
    #[doc = include_str!("../docs/daw/insert.md")]
    mod insert {}
    #[doc = include_str!("../docs/daw/plugins.md")]
    mod plugins {}
    #[doc = include_str!("../docs/daw/midi.md")]
    mod midi {}
    #[doc = include_str!("../docs/daw/record.md")]
    mod record {}
    #[doc = include_str!("../docs/daw/metronome.md")]
    mod metronome {}
    #[doc = include_str!("../docs/daw/export.md")]
    mod export {}
    #[doc = include_str!("../docs/daw/devices.md")]
    mod devices {}
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "files")]
    #[test]
    fn files_feature_is_wired_through() {
        use crate::audio::buffers::PlanarBuffer;
        use crate::audio::io::files::AudioFile;
        use crate::audio::SampleRate;

        let _ = crate::audio::io::FILES_FEATURE;
        let file = AudioFile {
            buffer: PlanarBuffer::new(1, 48),
            sample_rate: SampleRate::HZ_48K,
            bits_per_sample: Some(32),
        };
        let cd = file.resampled_to(SampleRate::CD).unwrap();
        assert_eq!(
            cd.frames(),
            crate::audio::io::files::resampled_frames(48, SampleRate::HZ_48K, SampleRate::CD)
        );
        assert!(crate::audio::io::files::decode_bytes(vec![0u8; 64], None).is_err());
    }
}
