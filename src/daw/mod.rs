//! Build a DAW, or any program that plays, records or mixes. One import
//! brings all of it: `use superb::daw::*;`
//!
//! * **Flows** are modules named after everyday tasks: [`session`],
//!   [`track`], [`clip`], [`marker`], [`transport`], [`send`], [`insert`],
//!   [`plugins`], [`midi`], [`record`], [`metronome`], [`export`] and
//!   [`devices`]. Each is a set of free functions over a
//!   [`session::Session`] (its memory, undo history, audio and running
//!   engine), and every function's docs end with a "Made of:" list of the
//!   calls it performs, so you can make those yourself.
//! * **[`plugins`]** finds and runs the plugins installed on the computer.
//!   To *make* one, see [`superb::plugin`](crate::plugin); one you wrote
//!   goes on a track with [`plugins::processor`].
//! * **[`primitives`]** are what the flows are made of: the mixer,
//!   automation, the session's memory with undo, and plugin hosting.
//! * **[`state`]** is the session as a screen wants it, with no UI
//!   attached; `bridge` (feature `bridge`) sends it to a React screen, and
//!   `app` (with `ui` too) opens that screen in a window.
//! * **[`sequence`]** writes notes from text for a MIDI clip. It knows no
//!   session, and no flow needs it.
//!
//! The types their calls take are here too: `TrackKind`, `Effect`,
//! `Instrument`, `SampleRate`, `TimePosition`, `PlanarBuffer`, `Result`
//! and so on.
//!
//! ```
//! use superb::daw::*;
//!
//! let mut set = session::new()?;
//! session::tempo(&mut set, 124.0)?;
//! let bass = track::add(&mut set, "Bass", TrackKind::Midi)?;
//! track::instrument(&mut set, bass, Instrument::Subtractive)?;
//! clip::add(&mut set, bass, sequence::notes("C2 . C2 Eb2 . G2 . Bb1", 0.5)?, TimePosition::ZERO)?;
//! insert::add(&mut set, bass, Effect::Compressor)?;
//! transport::start(&mut set)?;
//! assert!(session::steps::render_blocks(&mut set, 16)?.peak() > 0.05);
//! # let _ = std::fs::remove_dir_all(&set.folder);
//! # Ok::<(), SuperbError>(())
//! ```

#[cfg(all(feature = "ui", feature = "bridge"))]
mod app;
#[cfg(feature = "bridge")]
pub mod bridge;
pub mod clip;
pub mod devices;
pub mod export;
mod hosted;
pub mod insert;
pub mod marker;
pub mod metronome;
pub mod midi;
pub mod plugins;
pub mod primitives;
pub mod record;
pub mod send;
pub mod sequence;
pub mod session;
pub mod state;
pub mod track;
pub mod transport;

#[cfg(all(feature = "ui", feature = "bridge"))]
pub use app::{app, App, AppError, AppFailure};
pub use primitives::session::{Effect, Instrument, MidiNote, TrackKind};
pub use primitives::{ClipId, TrackId};

#[cfg(all(feature = "ui", feature = "bridge"))]
pub use crate::app_js;
pub use crate::audio::buffers::PlanarBuffer;
pub use crate::audio::{BeatPosition, Result, SampleRate, SuperbError, TimeDuration, TimePosition};

#[cfg(test)]
mod tests {
    use super::*;

    /// The website's DAW example, without the window and the sound card.
    #[test]
    fn the_daw_example_session_plays_both_tracks() {
        let mut set =
            session::create(session::scratch("daw-daw"), SampleRate::HZ_48K, 256).unwrap();
        session::tempo(&mut set, 124.0).unwrap();
        let bass = track::add(&mut set, "Bass", TrackKind::Midi).unwrap();
        track::instrument(&mut set, bass, Instrument::Subtractive).unwrap();
        clip::add(
            &mut set,
            bass,
            sequence::notes("C2 . C2 Eb2 . G2 . Bb1", 0.5).unwrap(),
            TimePosition::ZERO,
        )
        .unwrap();
        insert::add(&mut set, bass, Effect::Compressor).unwrap();
        let keys = track::add(&mut set, "Keys", TrackKind::Midi).unwrap();
        track::instrument(&mut set, keys, Instrument::Subtractive).unwrap();
        clip::add(
            &mut set,
            keys,
            sequence::notes("C4+Eb4+G4 . Bb3+D4+F4 .", 1.0).unwrap(),
            TimePosition::ZERO,
        )
        .unwrap();

        transport::start(&mut set).unwrap();
        let heard = session::steps::render_blocks(&mut set, 32).unwrap();
        assert!(heard.peak() > 0.05);
        assert!(track::peak(&set, bass).unwrap()[0] > 0.01);
        assert!(track::peak(&set, keys).unwrap()[0] > 0.01);

        // Saved and reopened, the instruments are still there.
        session::save(&mut set).unwrap();
        let folder = set.folder.clone();
        drop(set);
        let back = session::open(&folder, 256).unwrap();
        assert_eq!(
            back.memory.track(bass).unwrap().instrument(),
            Some(&Instrument::Subtractive)
        );
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_monitoring_instrument_track_plays_live_notes_and_stop_releases_clips() {
        use crate::audio::midi::{MidiChannel, Pitch, Velocity};
        let mut set =
            session::create(session::scratch("daw-live"), SampleRate::HZ_48K, 128).unwrap();
        let keys = track::add(&mut set, "keys", TrackKind::Midi).unwrap();
        track::instrument(&mut set, keys, Instrument::Subtractive).unwrap();
        track::monitor(&mut set, keys, true).unwrap();
        transport::start(&mut set).unwrap();
        session::steps::render_blocks(&mut set, 2).unwrap();
        let first = MidiChannel::new(0).unwrap();
        midi::play_note(
            &mut set,
            first,
            Pitch::MIDDLE_C,
            Velocity::new(100).unwrap(),
        )
        .unwrap();
        let heard = session::steps::render_blocks(&mut set, 8).unwrap();
        assert!(heard.peak() > 0.05, "live note");
        midi::release_note(&mut set, first, Pitch::MIDDLE_C).unwrap();
        // 250 ms of release at 48 kHz is under 100 blocks of 128.
        session::steps::render_blocks(&mut set, 100).unwrap();
        let after = session::steps::render_blocks(&mut set, 4).unwrap();
        assert!(after.peak() < 1e-3, "released: {}", after.peak());

        // A long clip note stops sounding after the transport stops.
        clip::add(
            &mut set,
            keys,
            sequence::notes("C3", 64.0).unwrap(),
            TimePosition::ZERO,
        )
        .unwrap();
        transport::seek(&mut set, TimePosition::ZERO).unwrap();
        transport::start(&mut set).unwrap();
        assert!(session::steps::render_blocks(&mut set, 8).unwrap().peak() > 0.05);
        transport::stop(&mut set).unwrap();
        session::steps::render_blocks(&mut set, 100).unwrap();
        assert!(session::steps::render_blocks(&mut set, 4).unwrap().peak() < 1e-3);
        let _ = std::fs::remove_dir_all(&set.folder);
    }

    #[test]
    fn instruments_only_go_on_midi_tracks_and_a_plugin_that_does_not_load_is_refused() {
        let mut set =
            session::create(session::scratch("daw-refuse"), SampleRate::HZ_48K, 64).unwrap();
        let vox = track::add(&mut set, "vox", TrackKind::Audio).unwrap();
        assert!(track::instrument(&mut set, vox, Instrument::Subtractive).is_err());
        let keys = track::add(&mut set, "keys", TrackKind::Midi).unwrap();
        let plugin = crate::daw::primitives::session::PluginRef {
            format: crate::daw::primitives::plugins::PluginFormat::Vst3,
            path: "/nowhere/Synth.vst3".into(),
            id: "00".into(),
        };
        assert!(track::instrument(&mut set, keys, Instrument::Plugin(plugin)).is_err());
        assert_eq!(set.memory.track(keys).unwrap().instrument(), None);
        track::instrument(&mut set, keys, Instrument::Subtractive).unwrap();
        track::instrument(&mut set, keys, None).unwrap();
        assert_eq!(set.memory.track(keys).unwrap().instrument(), None);
        session::undo(&mut set).unwrap();
        assert_eq!(
            set.memory.track(keys).unwrap().instrument(),
            Some(&Instrument::Subtractive)
        );
        let _ = std::fs::remove_dir_all(&set.folder);
    }

    /// Energy above a few kHz, roughly: the sum of squared differences
    /// between neighbouring samples. A darker filter makes it smaller.
    fn brightness(heard: &crate::audio::buffers::PlanarBuffer) -> f32 {
        heard
            .channel(0)
            .windows(2)
            .map(|w| (w[1] - w[0]).powi(2))
            .sum()
    }

    #[test]
    fn synth_parameters_are_heard_saved_and_undone() {
        let folder = session::scratch("daw-params");
        let mut set = session::create(&folder, SampleRate::HZ_48K, 256).unwrap();
        let bass = track::add(&mut set, "Bass", TrackKind::Midi).unwrap();
        track::instrument(&mut set, bass, Instrument::Subtractive).unwrap();
        let held = sequence::notes("A2 - - - - - - -", 1.0).unwrap();
        clip::add(&mut set, bass, held, TimePosition::ZERO).unwrap();
        let params = track::instrument_params(&set, bass).unwrap();
        let cutoff = params.iter().position(|p| p.name == "Cutoff").unwrap() as u32;

        transport::start(&mut set).unwrap();
        session::steps::render_blocks(&mut set, 8).unwrap();
        let bright = brightness(&session::steps::render_blocks(&mut set, 8).unwrap());
        // Live: the next block hears it, without a rebuild.
        track::instrument_param(&mut set, bass, cutoff, 100.0).unwrap();
        session::steps::render_blocks(&mut set, 2).unwrap();
        let dark = brightness(&session::steps::render_blocks(&mut set, 8).unwrap());
        assert!(dark < bright * 0.5, "{dark} vs {bright}");
        // Clamped to the range; an unknown id is refused.
        track::instrument_param(&mut set, bass, cutoff, 1.0).unwrap();
        assert_eq!(track::instrument_value(&set, bass, cutoff), Some(20.0));
        assert!(track::instrument_param(&mut set, bass, 99, 1.0).is_err());
        track::instrument_param(&mut set, bass, cutoff, 100.0).unwrap();

        // Saved and reopened.
        session::save(&mut set).unwrap();
        drop(set);
        let mut set = session::open(&folder, 256).unwrap();
        assert_eq!(track::instrument_value(&set, bass, cutoff), Some(100.0));
        // Taking the instrument away forgets its settings; undo brings both back.
        track::instrument(&mut set, bass, None).unwrap();
        assert_eq!(track::instrument_value(&set, bass, cutoff), None);
        track::instrument(&mut set, bass, Instrument::Subtractive).unwrap();
        assert_eq!(track::instrument_value(&set, bass, cutoff), Some(1_200.0));
        session::undo(&mut set).unwrap();
        session::undo(&mut set).unwrap();
        assert_eq!(track::instrument_value(&set, bass, cutoff), Some(100.0));
        let _ = std::fs::remove_dir_all(&folder);
    }
}
