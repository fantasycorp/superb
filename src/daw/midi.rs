//! MIDI: play notes, send messages, connect a keyboard.
//!
//! A MIDI track stores notes. They are not a waveform. With monitor on,
//! [`session::steps::build_mixer`](crate::daw::session::steps::build_mixer) puts
//! a synth on that track's strip so notes arriving now (`play_note`,
//! [`send`], or a connected port) become audio. It is still a MIDI track.
//! Notes can come from your program or, with the `midi-io` feature, from a
//! hardware port (`connect_input`; `devices::midi_inputs` lists them).
//!
//! Made of `superb::audio::midi` (messages), the engine's MIDI queue
//! in `superb::audio::io` (`Engine::live`), and the synth
//! [`session::steps::build_mixer`](crate::daw::session::steps::build_mixer) adds
//! on a monitoring MIDI track.
//!
//! ```
//! use superb::daw::primitives::session::TrackKind;
//! use superb::audio::midi::{MidiChannel, Pitch, Velocity};
//! use superb::audio::SampleRate;
//! use superb::daw::{midi, session, track, transport};
//!
//! let folder = std::env::temp_dir().join(format!("superb-midi-example-{}", std::process::id()));
//! let mut session = session::create(&folder, SampleRate::HZ_48K, 64)?;
//! let keys = track::add(&mut session, "keys", TrackKind::Midi)?;
//! track::monitor(&mut session, keys, true)?;
//! transport::start(&mut session)?;
//! assert!(session::steps::render_blocks(&mut session, 2)?.is_silent());
//! // Note 69 is A4, 440 Hz, in equal temperament (notes run `0..=127`,
//! // from 8.1757989156 Hz to 12543.8539514 Hz).
//! let first = MidiChannel::new(0)?;
//! midi::play_note(&mut session, first, Pitch::A4, Velocity::new(100)?)?;
//! let sounding = session::steps::render_blocks(&mut session, 4)?;
//! assert!(sounding.peak() > 0.5, "peak {}", sounding.peak());
//! midi::release_note(&mut session, first, Pitch::A4)?;
//! let released = session::steps::render_blocks(&mut session, 4)?;
//! assert!(released.channel(0)[128..].iter().all(|&s| s == 0.0));
//! let _ = std::fs::remove_dir_all(&folder);
//! # Ok::<(), superb::audio::SuperbError>(())
//! ```

#[cfg(feature = "midi-io")]
use crate::audio::midi::MidiInputId;
use crate::audio::midi::{MidiChannel, MidiMessage, Pitch, TimestampedMessage, Velocity};
use crate::audio::Result;
use crate::daw::session::Session;

/// Plays a note on the engine's software input. It sounds at the start of
/// the next block on every monitoring track. A velocity of `0` releases
/// the note. The values are checked when they are made
/// (`MidiChannel::new`, `Pitch::new`, `Velocity::new`), so the only error
/// left is a full queue.
///
/// Made of: `MidiMessage::note_on` → [`send`].
pub fn play_note(
    session: &mut Session,
    channel: MidiChannel,
    pitch: Pitch,
    velocity: Velocity,
) -> Result<()> {
    send(
        session,
        MidiMessage::note_on(channel, pitch.value(), velocity.value())?,
    )
}

/// Releases a note started with [`play_note`].
///
/// Made of: `MidiMessage::note_off` → [`send`].
pub fn release_note(session: &mut Session, channel: MidiChannel, pitch: Pitch) -> Result<()> {
    send(session, MidiMessage::note_off(channel, pitch.value(), 0)?)
}

/// Queues any MIDI message for the start of the engine's next block.
///
/// Made of: `EngineHandle::push_midi` with a zero timestamp.
pub fn send(session: &mut Session, message: MidiMessage) -> Result<()> {
    session.engine.push_midi(TimestampedMessage {
        timestamp_us: 0,
        message,
    })
}

/// Connects a hardware MIDI input (an id from
/// [`devices::midi_inputs`](crate::daw::devices::midi_inputs)) to the
/// engine. Its notes land at the start of the block they arrive in and play
/// on every monitoring track. The id is the system's own, so one saved from
/// an earlier run finds the same keyboard. The connection lives in
/// [`Session::midi_inputs`] until [`disconnect_input`]. A port already
/// connected is refused.
///
/// Made of: `MidiInputBridge::connect` → `EngineHandle::send(AddMidiInput)`.
#[cfg(feature = "midi-io")]
pub fn connect_input(session: &mut Session, port: &MidiInputId) -> Result<()> {
    if session.midi_inputs.iter().any(|b| b.id() == port) {
        return Err(crate::audio::SuperbError::InvalidState {
            why: "that MIDI input is already connected",
        });
    }
    let (bridge, consumer) = crate::audio::midi::input::MidiInputBridge::connect(port, 256)?;
    session
        .engine
        .send(crate::audio::io::EngineCommand::AddMidiInput(consumer))?;
    session.midi_inputs.push(bridge);
    Ok(())
}

/// Disconnects a MIDI input [`connect_input`] connected: its notes stop at
/// once and the engine's place for it is free for the next port.
///
/// Made of: removing the `MidiInputBridge` from [`Session::midi_inputs`] →
/// `MidiInputBridge::close` (the engine sees the queue abandoned).
#[cfg(feature = "midi-io")]
pub fn disconnect_input(session: &mut Session, port: &MidiInputId) -> Result<()> {
    let at = session
        .midi_inputs
        .iter()
        .position(|b| b.id() == port)
        .ok_or(crate::audio::SuperbError::InvalidState {
            why: "that MIDI input is not connected",
        })?;
    session.midi_inputs.remove(at).close();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::SampleRate;
    use crate::audio::SuperbError;
    use crate::daw::primitives::session::TrackKind;
    use crate::daw::primitives::TrackId;
    use crate::daw::session;
    use crate::daw::track;
    use crate::daw::transport;

    const R: SampleRate = SampleRate::HZ_48K;

    #[test]
    fn a_monitoring_track_sounds_when_a_note_arrives() {
        let mut session = session::create(session::scratch("keys"), R, 64).unwrap();
        let keys = track::add(&mut session, "keys", TrackKind::Midi).unwrap();
        assert!(!session.memory.track(keys).unwrap().state.monitor);
        track::monitor(&mut session, keys, true).unwrap();
        assert!(session.memory.track(keys).unwrap().state.monitor);
        transport::start(&mut session).unwrap();
        // Nothing played yet: silence.
        assert!(session::steps::render_blocks(&mut session, 2)
            .unwrap()
            .is_silent());
        play_note(
            &mut session,
            MidiChannel::new(0).unwrap(),
            Pitch::new(69).unwrap(),
            Velocity::new(100).unwrap(),
        )
        .unwrap();
        let sounding = session::steps::render_blocks(&mut session, 4).unwrap();
        assert!(sounding.peak() > 0.5, "peak {}", sounding.peak());
        release_note(
            &mut session,
            MidiChannel::new(0).unwrap(),
            Pitch::new(69).unwrap(),
        )
        .unwrap();
        let released = session::steps::render_blocks(&mut session, 4).unwrap();
        assert!(released.channel(0)[128..].iter().all(|&s| s == 0.0));
        // Monitor off: the synth is gone at the next rebuild. State, not an edit.
        let steps = session.history.undo_len();
        track::monitor(&mut session, keys, false).unwrap();
        assert_eq!(session.history.undo_len(), steps);
        play_note(
            &mut session,
            MidiChannel::new(0).unwrap(),
            Pitch::new(69).unwrap(),
            Velocity::new(100).unwrap(),
        )
        .unwrap();
        assert!(session::steps::render_blocks(&mut session, 4)
            .unwrap()
            .is_silent());
    }

    #[test]
    fn buses_do_not_monitor_and_bad_notes_are_refused() {
        let mut session = session::create(session::scratch("keys"), R, 64).unwrap();
        let fx = track::add(&mut session, "fx", TrackKind::Bus).unwrap();
        assert!(matches!(
            track::monitor(&mut session, fx, true),
            Err(SuperbError::InvalidArgument { .. })
        ));
        assert!(track::monitor(&mut session, TrackId::from_raw(99), true).is_err());
        // Out of range is refused where the value is made.
        assert!(MidiChannel::new(16).is_err(), "channel out of range");
        assert!(Pitch::new(200).is_err(), "note out of range");
        assert!(Velocity::new(128).is_err(), "velocity out of range");
        send(&mut session, MidiMessage::TimingClock).unwrap();
    }

    #[test]
    fn the_synth_holds_one_note_and_note_off_must_name_it() {
        let mut session = session::create(session::scratch("keys"), R, 64).unwrap();
        let keys = track::add(&mut session, "keys", TrackKind::Midi).unwrap();
        track::monitor(&mut session, keys, true).unwrap();
        transport::start(&mut session).unwrap();
        play_note(
            &mut session,
            MidiChannel::new(0).unwrap(),
            Pitch::new(60).unwrap(),
            Velocity::new(100).unwrap(),
        )
        .unwrap();
        session::steps::render_blocks(&mut session, 2).unwrap();
        play_note(
            &mut session,
            MidiChannel::new(0).unwrap(),
            Pitch::new(64).unwrap(),
            Velocity::new(90).unwrap(),
        )
        .unwrap();
        play_note(
            &mut session,
            MidiChannel::new(0).unwrap(),
            Pitch::new(67).unwrap(),
            Velocity::new(90).unwrap(),
        )
        .unwrap();
        let sounding = session::steps::render_blocks(&mut session, 4).unwrap();
        assert!(sounding.peak() > 0.4, "peak {}", sounding.peak());
        // 60 is not sounding; its note-off does not silence 67.
        release_note(
            &mut session,
            MidiChannel::new(0).unwrap(),
            Pitch::new(60).unwrap(),
        )
        .unwrap();
        let still = session::steps::render_blocks(&mut session, 2).unwrap();
        assert!(still.peak() > 0.4, "peak {}", still.peak());
        release_note(
            &mut session,
            MidiChannel::new(0).unwrap(),
            Pitch::new(67).unwrap(),
        )
        .unwrap();
        let released = session::steps::render_blocks(&mut session, 4).unwrap();
        assert!(released.channel(0)[128..].iter().all(|&s| s == 0.0));
    }
}
