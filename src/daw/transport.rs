//! The transport bar: start, stop, seek, loop, and where the playhead is.
//!
//! Every function sends a command to the running engine, which applies it
//! at the start of its next block, or reads what the engine published after
//! its last block. Only [`looping`] touches the memory: whether playback
//! loops is saved with the session, like a track's mute.
//!
//! Made of `superb::audio::io` (`Engine::live`) (`EngineHandle::send`, the
//! position and state atomics).
//!
//! ```
//! use superb::audio::buffers::PlanarBuffer;
//! use superb::daw::primitives::session::TrackKind;
//! use superb::audio::transport::TransportState;
//! use superb::audio::{SampleRate, TimePosition};
//! use superb::daw::{clip, session, track, transport};
//!
//! let folder = std::env::temp_dir().join(format!(
//!     "superb-transport-example-{}",
//!     std::process::id()
//! ));
//! let mut session = session::create(&folder, SampleRate::HZ_48K, 64)?;
//! let vox = track::add(&mut session, "vox", TrackKind::Audio)?;
//! let mut tone = PlanarBuffer::new(2, 400);
//! tone.fill(0.5);
//! clip::add(&mut session, vox, tone, TimePosition::ZERO)?;
//! transport::start(&mut session)?;
//! let audio = session::steps::render_blocks(&mut session, 10)?;
//! assert_eq!(audio.frames(), 640);
//! let level = audio.channel(0)[300].abs();
//! assert!(level > 0.3 && level < 0.4, "level {level}");
//! assert_eq!(transport::playhead(&session), TimePosition::from_samples(640));
//! assert_eq!(transport::state(&session), TransportState::Playing);
//! let _ = std::fs::remove_dir_all(&folder);
//! # Ok::<(), superb::audio::SuperbError>(())
//! ```

use crate::audio::io::EngineCommand;
use crate::audio::transport::{At, TransportState};
use crate::audio::{Result, TimePosition};
use crate::daw::session::Session;

/// Starts playing from where the playhead is. Rebuilds the mixer first if
/// the memory changed since it was built.
///
/// Made of: [`session::steps::rebuild`](crate::daw::session::steps::rebuild)
/// when needed → `EngineHandle::send(Play)`.
pub fn start(session: &mut Session) -> Result<()> {
    if session.needs_rebuild {
        crate::daw::session::steps::rebuild(session)?;
    }
    session.engine.send(EngineCommand::Play)
}

/// Stops the transport where it is.
///
/// Made of: `EngineHandle::send(Stop)`.
pub fn stop(session: &mut Session) -> Result<()> {
    session.engine.send(EngineCommand::Stop)
}

/// Moves the playhead: to a sample position, a beat, or a bar
/// (`At::bar(9)`). Works while stopped or rolling.
///
/// Made of: `TempoMap::position` → `EngineHandle::send(Seek)`.
pub fn seek(session: &mut Session, to: impl Into<At>) -> Result<()> {
    let to = session.memory.tempo_map().position(to.into())?;
    session.engine.send(EngineCommand::Seek(to))
}

/// Moves the playhead to the start of the session.
///
/// Made of: [`seek`] to zero.
pub fn rewind(session: &mut Session) -> Result<()> {
    seek(session, TimePosition::ZERO)
}

/// Turns looping on or off. It covers the whole session, from the start to
/// the end of the last clip, or the range set with
/// [`session::loop_range`](crate::daw::session::loop_range). A recording does
/// not loop over the whole session, only over a range that was set. State,
/// like mute: saved with the session, applied at the engine's next block,
/// not an undo step.
///
/// Made of: `Memory::set_looping` through `session::set_state` →
/// `EngineHandle::send(SetLoopEnabled)`.
pub fn looping(session: &mut Session, on: bool) -> Result<()> {
    crate::daw::session::set_state(session, |m| {
        m.set_looping(on);
        Ok(())
    })?;
    session.engine.send(EngineCommand::SetLoopEnabled(on))
}

/// Where the playhead is: the position after the last block the engine
/// rendered, or where the last [`seek`] sent it if no block has run since.
///
/// Made of: `EngineHandle::position`.
pub fn playhead(session: &Session) -> TimePosition {
    session.engine.position()
}

/// The transport state after the last block the engine rendered.
///
/// Made of: `EngineHandle::state`.
pub fn state(session: &Session) -> TransportState {
    session.engine.state()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::buffers::PlanarBuffer;
    use crate::audio::transport::LoopRange;
    use crate::audio::SampleRate;
    use crate::daw::primitives::session::TrackKind;
    use crate::daw::session;
    use crate::daw::track;

    const R: SampleRate = SampleRate::HZ_48K;

    /// A session with one audio track playing a cached 0.5 tone from 0..400 frames.
    fn tone_rig() -> (Session, crate::daw::primitives::TrackId) {
        let mut session = session::create(session::scratch("tone"), R, 64).unwrap();
        let vox = track::add(&mut session, "vox", TrackKind::Audio).unwrap();
        let mut tone = PlanarBuffer::new(2, 400);
        tone.fill(0.5);
        session.audio.insert("tone.wav", tone);
        crate::daw::clip::add(&mut session, vox, "tone.wav", TimePosition::ZERO).unwrap();
        (session, vox)
    }

    #[test]
    fn start_rebuilds_and_the_clip_is_heard_at_its_place() {
        let (mut session, vox) = tone_rig();
        assert!(session.needs_rebuild);
        start(&mut session).unwrap();
        assert!(!session.needs_rebuild);
        assert!(session.mixer.strip(vox).is_some());
        let audio = session::steps::render_blocks(&mut session, 10).unwrap(); // 640 frames
        assert_eq!(audio.frames(), 640);
        // Constant-power pan at centre: 0.5 * ~0.707 per side once the ramp settled.
        let level = audio.channel(0)[300].abs();
        assert!(level > 0.3 && level < 0.4, "level {level}");
        assert!(
            audio.channel(0)[500..].iter().all(|&s| s.abs() < 1e-6),
            "silent after the clip"
        );
        assert_eq!(playhead(&session), TimePosition::from_samples(640));
        assert_eq!(state(&session), TransportState::Playing);
    }

    #[test]
    fn stop_seek_rewind_and_loop() {
        let (mut session, _) = tone_rig();
        seek(&mut session, TimePosition::from_samples(1_000)).unwrap();
        session::steps::render_blocks(&mut session, 1).unwrap();
        assert_eq!(
            playhead(&session),
            TimePosition::from_samples(1_000),
            "stopped: no motion"
        );
        start(&mut session).unwrap();
        session::steps::render_blocks(&mut session, 2).unwrap();
        assert_eq!(playhead(&session), TimePosition::from_samples(1_128));
        stop(&mut session).unwrap();
        session::steps::render_blocks(&mut session, 1).unwrap();
        assert_eq!(state(&session), TransportState::Stopped);
        rewind(&mut session).unwrap();
        session::steps::render_blocks(&mut session, 1).unwrap();
        assert_eq!(playhead(&session), TimePosition::ZERO);

        let range = LoopRange::new(TimePosition::ZERO, TimePosition::from_samples(100)).unwrap();
        session::loop_range(&mut session, Some(range)).unwrap();
        looping(&mut session, true).unwrap();
        start(&mut session).unwrap();
        session::steps::render_blocks(&mut session, 3).unwrap(); // 192 frames through a 100-frame loop
        assert_eq!(playhead(&session), TimePosition::from_samples(92));
    }

    #[test]
    fn looping_covers_the_whole_session_until_a_range_is_set() {
        let (mut session, vox) = tone_rig(); // 400 frames
        looping(&mut session, true).unwrap();
        start(&mut session).unwrap();
        session::steps::render_blocks(&mut session, 7).unwrap(); // 448 frames
        assert_eq!(playhead(&session), TimePosition::from_samples(48));

        // The loop follows the session as clips come and go.
        crate::daw::clip::add(
            &mut session,
            vox,
            "tone.wav",
            TimePosition::from_samples(400),
        )
        .unwrap();
        rewind(&mut session).unwrap();
        session::steps::render_blocks(&mut session, 13).unwrap(); // 832 frames
        assert_eq!(playhead(&session), TimePosition::from_samples(32));

        // A range takes over, and clearing it gives the whole session back.
        let range = LoopRange::new(TimePosition::ZERO, TimePosition::from_samples(100)).unwrap();
        session::loop_range(&mut session, Some(range)).unwrap();
        rewind(&mut session).unwrap();
        session::steps::render_blocks(&mut session, 3).unwrap();
        assert_eq!(playhead(&session), TimePosition::from_samples(92));
        session::loop_range(&mut session, None).unwrap();
        rewind(&mut session).unwrap();
        session::steps::render_blocks(&mut session, 3).unwrap();
        assert_eq!(playhead(&session), TimePosition::from_samples(192));

        looping(&mut session, false).unwrap();
        rewind(&mut session).unwrap();
        session::steps::render_blocks(&mut session, 13).unwrap();
        assert_eq!(playhead(&session), TimePosition::from_samples(832));
    }

    #[test]
    fn looping_an_empty_session_just_plays() {
        let mut session = session::create(session::scratch("empty-loop"), R, 64).unwrap();
        looping(&mut session, true).unwrap();
        start(&mut session).unwrap();
        session::steps::render_blocks(&mut session, 3).unwrap();
        assert_eq!(playhead(&session), TimePosition::from_samples(192));
    }

    #[test]
    fn looping_is_saved_state_and_reaches_the_engine_on_open() {
        let (mut session, _) = tone_rig();
        let dir = session.folder.clone();
        let range = LoopRange::new(TimePosition::ZERO, TimePosition::from_samples(100)).unwrap();
        session::loop_range(&mut session, Some(range)).unwrap();
        session::state_file(&mut session, Some(dir.join("state.json"))).unwrap();
        let steps = session.history.undo_len();
        looping(&mut session, true).unwrap();
        assert!(session.memory.looping());
        assert_eq!(session.history.undo_len(), steps, "state, not an edit");
        session::save(&mut session).unwrap();

        // Reopened with its state file: the memory remembers, and the first
        // start tells the engine.
        let mut again = session::open(&dir, 64).unwrap();
        session::state_file(&mut again, Some(dir.join("state.json"))).unwrap();
        assert!(again.memory.looping());
        assert_eq!(again.memory.loop_range(), Some(range));
        start(&mut again).unwrap();
        session::steps::render_blocks(&mut again, 3).unwrap(); // 192 frames through a 100-frame loop
        assert_eq!(playhead(&again), TimePosition::from_samples(92));

        // Back in the original session, undoing the range edit reaches the
        // engine at the next rebuild, which the next render runs.
        assert!(session::undo(&mut session).unwrap());
        assert_eq!(session.memory.loop_range(), None);
        start(&mut session).unwrap();
        rewind(&mut session).unwrap();
        session::steps::render_blocks(&mut session, 3).unwrap();
        assert_eq!(
            playhead(&session),
            TimePosition::from_samples(192),
            "the whole session, 400 frames, not the 100 any more"
        );
        looping(&mut session, false).unwrap();
        assert!(!session.memory.looping());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
