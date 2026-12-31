//! The transport as a read model and its intents.

use std::fmt;

use crate::audio::transport::TransportState;
use crate::audio::{BeatPosition, Result};
use crate::daw::session::Session;
use crate::daw::{metronome, session, transport};

/// A position as bars.beats.sixteenths, each counted from 1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Position {
    /// The bar, from 1.
    pub bar: i64,
    /// The beat in the bar, from 1.
    pub beat: i64,
    /// The sixteenth in the beat, from 1.
    pub sixteenth: i64,
}

impl fmt::Display for Position {
    /// `1.1.1`; a width pads it (`{:>7}` gives `  1.1.1`).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(&format!("{}.{}.{}", self.bar, self.beat, self.sixteenth))
    }
}

/// What a transport bar shows, read from the session at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transport {
    /// Playing or recording.
    pub playing: bool,
    /// Recording.
    pub recording: bool,
    /// The loop range is on.
    pub looping: bool,
    /// The metronome is on.
    pub click: bool,
    /// Beats a minute at the start.
    pub tempo: f64,
    /// Time signature at the start: (beats in a bar, note value).
    pub meter: (u32, u32),
    /// The playhead in beats.
    pub beats: f64,
    /// The playhead as bars.beats.sixteenths in the meter at the start.
    pub position: Position,
}

impl Transport {
    /// Reads the transport.
    pub fn read(session: &Session) -> Transport {
        let map = session.memory.tempo_map();
        let meter = map.meter_at(BeatPosition::ZERO);
        let state = transport::state(session);
        let beats = map.samples_to_beat(transport::playhead(session)).beats();
        let per_bar = f64::from(meter.numerator()).max(1.0);
        let bar = (beats / per_bar).floor();
        let in_bar = beats - bar * per_bar;
        Transport {
            playing: state != TransportState::Stopped,
            recording: state == TransportState::Recording,
            looping: session.memory.looping(),
            click: session.memory.metronome().enabled,
            tempo: map.tempo_at(BeatPosition::ZERO),
            meter: (u32::from(meter.numerator()), u32::from(meter.denominator())),
            beats,
            position: Position {
                bar: bar as i64 + 1,
                beat: in_bar.floor() as i64 + 1,
                sixteenth: (in_bar.fract() * 4.0).floor() as i64 + 1,
            },
        }
    }

    /// Starts playing.
    pub fn play(session: &mut Session) -> Result<()> {
        transport::start(session)
    }

    /// Stops; when already stopped, goes back to the start, as in Live.
    pub fn stop(session: &mut Session) -> Result<()> {
        if transport::state(session) == TransportState::Stopped {
            transport::rewind(session)
        } else {
            transport::stop(session)
        }
    }

    /// Stops where it is, so the next [`play`](Transport::play) carries on
    /// from here. Does nothing when stopped.
    pub fn pause(session: &mut Session) -> Result<()> {
        if transport::state(session) == TransportState::Stopped {
            Ok(())
        } else {
            transport::stop(session)
        }
    }

    /// Starts recording from the default audio input onto the armed tracks
    /// ([`crate::daw::record::start`]), or stops the recording running
    /// ([`crate::daw::record::stop`]). Starting needs an armed track.
    #[cfg(feature = "devices")]
    pub fn record(session: &mut Session) -> Result<()> {
        if session.recording.is_some() {
            crate::daw::record::stop(session).map(|_| ())
        } else {
            crate::daw::record::start(session, crate::daw::record::Source::Device(None))
        }
    }

    /// Plays when stopped, stops when playing (a space bar).
    pub fn toggle(session: &mut Session) -> Result<()> {
        if transport::state(session) == TransportState::Stopped {
            transport::start(session)
        } else {
            transport::stop(session)
        }
    }

    /// Sets the tempo at the start; a drag is one undo step.
    pub fn set_tempo(session: &mut Session, bpm: f64) -> Result<()> {
        session::tempo(session, bpm)
    }

    /// Turns the loop on or off.
    pub fn set_loop(session: &mut Session, on: bool) -> Result<()> {
        transport::looping(session, on)
    }

    /// Turns the metronome on or off.
    pub fn set_click(session: &mut Session, on: bool) -> Result<()> {
        metronome::on(session, on)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daw::session::steps::render_blocks;
    use crate::daw::state::tests::daw;

    #[test]
    fn stop_twice_rewinds_and_the_position_counts_from_one() {
        let (mut set, _, _) = daw();
        let t = Transport::read(&set);
        assert!(!t.playing && !t.looping);
        assert_eq!(
            (t.meter, t.position.to_string()),
            ((4, 4), "1.1.1".to_string())
        );
        assert_eq!(format!("{:>7}", t.position), "  1.1.1");
        Transport::play(&mut set).unwrap();
        render_blocks(&mut set, 200).unwrap(); // 200 × 256 frames at 48 kHz ≈ 2.1 beats at 120
        let t = Transport::read(&set);
        assert!(t.playing);
        assert_eq!((t.position.bar, t.position.beat), (1, 3));
        Transport::stop(&mut set).unwrap();
        render_blocks(&mut set, 1).unwrap(); // the engine takes commands at a block
        assert!(
            Transport::read(&set).beats > 2.0,
            "the first stop keeps the place"
        );
        Transport::stop(&mut set).unwrap();
        render_blocks(&mut set, 1).unwrap();
        assert_eq!(
            Transport::read(&set).beats,
            0.0,
            "the second goes to the start"
        );
        Transport::play(&mut set).unwrap();
        render_blocks(&mut set, 100).unwrap();
        Transport::pause(&mut set).unwrap();
        render_blocks(&mut set, 1).unwrap();
        let held = Transport::read(&set).beats;
        assert!(held > 0.5, "a pause keeps the place");
        Transport::pause(&mut set).unwrap();
        render_blocks(&mut set, 1).unwrap();
        assert_eq!(Transport::read(&set).beats, held, "and a second one too");
        Transport::set_tempo(&mut set, 90.0).unwrap();
        Transport::set_click(&mut set, true).unwrap();
        let t = Transport::read(&set);
        assert_eq!((t.tempo, t.click), (90.0, true));
        let _ = std::fs::remove_dir_all(&set.folder);
    }
}
