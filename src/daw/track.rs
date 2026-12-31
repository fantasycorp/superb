//! Tracks: add them, name them, set their state, read their meters, archive
//! them.
//!
//! A track's *state* (mute, solo, arm, monitor, input, volume, pan, where
//! its output goes) is what the strip shows. Monitoring is hearing the
//! track's input live: a synth on a MIDI track so incoming notes become
//! audio, the session's audio input on an audio track. Switches (mute, solo, arm,
//! monitor) are saved with the session, heard at the next block and never
//! undo steps. Volume and pan are edits: they coalesce in the undo history
//! and reach the live strip at once. Adding, archiving and routing change
//! the mixer's shape, so they rebuild it (at once while a device is
//! playing, otherwise at the next start).
//!
//! Made of `superb::daw::primitives::session` (the memory's tracks and their
//! commands) and `superb::daw::primitives::mixer` (`StripParams`, the live side).
//!
//! ```
//! use superb::audio::buffers::PlanarBuffer;
//! use superb::daw::primitives::session::TrackKind;
//! use superb::audio::{SampleRate, TimePosition};
//! use superb::daw::{session, track, transport};
//!
//! let folder = std::env::temp_dir().join(format!("superb-track-example-{}", std::process::id()));
//! let mut session = session::create(&folder, SampleRate::HZ_48K, 64)?;
//! let vox = track::add(&mut session, "vox", TrackKind::Audio)?;
//! let mut tone = PlanarBuffer::new(2, 4_000);
//! tone.fill(0.5);
//! superb::daw::clip::add(&mut session, vox, tone, TimePosition::ZERO)?;
//! assert!(track::peak(&session, vox).is_none());
//! transport::start(&mut session)?;
//! session::steps::render_blocks(&mut session, 4)?;
//! let [left, right] = track::peak(&session, vox).unwrap();
//! assert!(left > 0.3 && right > 0.3);
//! // Reading the meter resets the hold.
//! assert_eq!(track::peak(&session, vox).unwrap(), [0.0, 0.0]);
//! let _ = std::fs::remove_dir_all(&folder);
//! # Ok::<(), superb::audio::SuperbError>(())
//! ```

use crate::audio::{Result, SuperbError};
use crate::daw::primitives::plugins::{HostedEditor, ParamChange, ParamInfo};
use crate::daw::primitives::session::commands::{
    self, AddTrack, ArchiveTrack, MoveTrack, SetTrackOutput,
};
use crate::daw::primitives::session::{Input, Instrument, Track, TrackKind};
use crate::daw::primitives::TrackId;
use crate::daw::session::Session;
use crate::plugin::{Param, SubtractiveVoice, Voice};

/// Adds a track at the end. `TrackKind::Bus` makes a bus.
///
/// Made of: `Memory::allocate_track_id` → `Track::with_id` → push
/// `AddTrack`; rebuilds the mixer.
pub fn add(session: &mut Session, name: &str, kind: TrackKind) -> Result<TrackId> {
    let id = session.memory.allocate_track_id();
    crate::daw::session::structural(session, AddTrack::new(Track::with_id(id, name, kind)))?;
    Ok(id)
}

/// Gives a MIDI track an instrument, the source that plays its notes, or
/// takes it away with `None`. One undo step; rebuilds the mixer.
///
/// `Instrument::Subtractive` is the built-in subtractive synth
/// ([`crate::plugin::Subtractive`]). `Instrument::Plugin` hosts a VST3 (feature
/// `vst3`) or CLAP instrument: it is loaded here, so one that cannot be
/// loaded, or does not have as many outputs as the session has channels,
/// is refused; it then plays the track's clips and, while the track
/// monitors, live MIDI, and keeps running across rebuilds. Its parameters
/// are [`instrument_plugin_params`]. The instrument it replaces has its
/// state kept in the undo step, so undo brings it back as it was. Giving
/// a track the instrument it already has changes nothing.
///
/// ```
/// use superb::daw::primitives::session::{Instrument, TrackKind};
/// use superb::audio::TimePosition;
/// use superb::daw::{clip, sequence, session, track, transport};
///
/// let mut session = session::new()?;
/// let bass = track::add(&mut session, "bass", TrackKind::Midi)?;
/// track::instrument(&mut session, bass, Instrument::Subtractive)?;
/// clip::add(&mut session, bass, sequence::notes("A2 C3 E3", 0.5)?, TimePosition::ZERO)?;
/// transport::start(&mut session)?;
/// let heard = session::steps::render_blocks(&mut session, 8)?;
/// assert!(heard.peak() > 0.05);
/// let _ = std::fs::remove_dir_all(&session.folder);
/// # Ok::<(), superb::audio::SuperbError>(())
/// ```
///
/// Made of: `session::plugins::store_instrument_state` (the plugin being
/// replaced) → [`Session::plugin_loader`] (a new plugin) →
/// `commands::set_track_instrument` through `session::structural`.
pub fn instrument(
    session: &mut Session,
    track: TrackId,
    instrument: impl Into<Option<Instrument>>,
) -> Result<()> {
    let instrument = instrument.into();
    let current = session.memory.track(track)?;
    if current.kind != TrackKind::Midi {
        return Err(SuperbError::InvalidArgument {
            what: "only MIDI tracks take an instrument",
        });
    }
    if current.instrument() == instrument.as_ref() {
        return Ok(());
    }
    // The undo step keeps what the track holds now: the running plugin's
    // state goes there first.
    crate::daw::session::plugins::store_instrument_state(session, Some(track));
    if let Some(Instrument::Plugin(plugin)) = &instrument {
        crate::daw::session::plugins::load_new_instrument(session, track, plugin)?;
    }
    crate::daw::session::structural(
        session,
        commands::set_track_instrument(track, instrument, Vec::new()),
    )
}

/// The parameters of a track's plugin instrument, in the plugin's order:
/// each one's id, name, range (plain units) and default, without the ones
/// the plugin marks hidden (MIDI controller mappings, say). Set one with
/// [`instrument_param`] by its id. Loads the plugin if the session has not
/// yet; refused for a track whose instrument is not a plugin.
///
/// Made of: [`Session::plugin_loader`] when needed → `LoadedPlugin::params`
/// without the hidden ones.
pub fn instrument_plugin_params(session: &mut Session, track: TrackId) -> Result<Vec<ParamInfo>> {
    ensure_plugin(session, track)?;
    Ok(crate::daw::plugins::visible(
        &crate::daw::session::plugins::loaded_instrument(session, track)?.params,
    ))
}

/// Whether the plugin instrument on `track` has a window of its own that
/// [`create_instrument_editor`] can open.
///
/// Made of: `LoadedPlugin::has_editor`.
pub fn instrument_has_editor(session: &mut Session, track: TrackId) -> Result<bool> {
    ensure_plugin(session, track)?;
    Ok(crate::daw::session::plugins::loaded_instrument(session, track)?.has_editor())
}

/// The own window ([`HostedEditor`]) of the plugin instrument on `track`, to
/// attach inside a window of yours; see
/// [`plugins::create_editor`](crate::daw::plugins::create_editor).
///
/// Made of: `LoadedPlugin::create_editor`.
pub fn create_instrument_editor(
    session: &mut Session,
    track: TrackId,
) -> Result<Box<dyn HostedEditor>> {
    ensure_plugin(session, track)?;
    crate::daw::session::plugins::loaded_instrument(session, track)?.create_editor()
}

/// Makes sure a track's plugin instrument is loaded.
fn ensure_plugin(session: &mut Session, track: TrackId) -> Result<()> {
    let t = session.memory.track(track)?;
    if crate::daw::session::plugins::plugin_instrument(t).is_none() {
        return Err(SuperbError::InvalidArgument {
            what: "the track's instrument is not a plugin",
        });
    }
    crate::daw::session::plugins::ensure_instrument(
        &mut session.instrument_plugins,
        &mut session.plugin_loader,
        t,
        session.channels,
        &mut session.warnings,
    );
    Ok(())
}

/// The parameters of a track's instrument: what a device panel shows. Empty
/// for a track with no instrument.
///
/// Made of: `Track::instrument` → the instrument's `Processor::params`.
pub fn instrument_params(session: &Session, track: TrackId) -> Result<&'static [Param]> {
    Ok(match session.memory.track(track)?.instrument() {
        Some(Instrument::Subtractive) => SubtractiveVoice::PARAMS,
        Some(Instrument::Plugin(_)) | None => &[],
    })
}

/// Sets one parameter of a track's instrument, in its plain units (Hz, ms,
/// 0..1), clamped to its range. Heard at the next block; saved with the
/// session; a drag of one control is one undo step.
///
/// ```
/// use superb::daw::*;
///
/// let folder = std::env::temp_dir().join(format!("superb-instrument-param-{}", std::process::id()));
/// let mut set = session::create(&folder, SampleRate::HZ_48K, 256)?;
/// let bass = track::add(&mut set, "Bass", TrackKind::Midi)?;
/// track::instrument(&mut set, bass, Instrument::Subtractive)?;
/// let cutoff = track::instrument_params(&set, bass)?[0]; // parameter 0
/// assert_eq!(cutoff.name, "Cutoff");
/// track::instrument_param(&mut set, bass, 0, 400.0)?;
/// assert_eq!(track::instrument_value(&set, bass, 0), Some(400.0));
/// session::undo(&mut set)?;
/// assert_eq!(track::instrument_value(&set, bass, 0), Some(cutoff.default));
/// let _ = std::fs::remove_dir_all(&folder);
/// # Ok::<(), SuperbError>(())
/// ```
///
/// On a plugin instrument `param` is the plugin's parameter id
/// ([`instrument_plugin_params`]) and the value is in the plugin's plain
/// units.
///
/// Made of: `commands::set_track_instrument_param` through `session::edit`,
/// then `MixerHandles::instrument` → `InstrumentControls::set` (built-in),
/// or `MixerHandles::instrument_plugin` → its parameter queue (plugin).
pub fn instrument_param(
    session: &mut Session,
    track: TrackId,
    param: u32,
    value: f32,
) -> Result<()> {
    if !value.is_finite() {
        return Err(SuperbError::InvalidArgument { what: "value" });
    }
    if let Some(Instrument::Plugin(_)) = session.memory.track(track)?.instrument() {
        return plugin_param(session, track, param, f64::from(value));
    }
    let Some(spec) = instrument_params(session, track)?.get(param as usize) else {
        return Err(SuperbError::InvalidArgument {
            what: "the track's instrument has no such parameter",
        });
    };
    let value = spec.clamp(value);
    crate::daw::session::edit(
        session,
        commands::set_track_instrument_param(track, param, f64::from(value)),
    )?;
    if let Some(live) = session.mixer.instrument(track) {
        live.set(param, value);
    }
    Ok(())
}

/// A plugin instrument's parameter, clamped to its range.
fn plugin_param(session: &mut Session, track: TrackId, param: u32, value: f64) -> Result<()> {
    use crate::daw::session::plugins;
    ensure_plugin(session, track)?;
    let info = plugins::loaded_instrument(session, track)?
        .params
        .iter()
        .find(|info| info.id.raw() == param)
        .ok_or(SuperbError::NotFound {
            kind: "plugin parameter",
            id: u64::from(param),
        })?;
    let value = value.clamp(info.min, info.max);
    crate::daw::session::edit(
        session,
        commands::set_track_instrument_param(track, param, value),
    )?;
    if let Some(live) = session.mixer.instrument_plugin_mut(track) {
        if live.params.push(ParamChange::new(param, value)).is_ok() {
            plugins::note_instrument_sent(session, track, param, value);
        }
    } else {
        plugins::set_waiting_instrument_param(session, track, param, value);
    }
    Ok(())
}

/// One parameter of a track's instrument: the running value, else the
/// saved one, else the default. `None` for a parameter the instrument does
/// not have. A plugin instrument's is read from the plugin, by its id.
///
/// Made of: `MixerHandles::instrument` → `InstrumentControls::get`, else
/// `Track::instrument_param`, else `Param::default`.
pub fn instrument_value(session: &Session, track: TrackId, param: u32) -> Option<f32> {
    let t = session.memory.track(track).ok()?;
    if let Some(Instrument::Plugin(_)) = t.instrument() {
        let loaded = crate::daw::session::plugins::loaded_instrument(session, track).ok();
        if let Some(value) = loaded.and_then(|p| p.value(param).ok()) {
            return Some(value as f32);
        }
        if let Some(saved) = t.instrument_param(param) {
            return Some(saved as f32);
        }
        let info = loaded?.params.iter().find(|i| i.id.raw() == param)?;
        return Some(info.default as f32);
    }
    let spec = instrument_params(session, track)
        .ok()?
        .get(param as usize)?;
    if let Some(live) = session.mixer.instrument(track).and_then(|c| c.get(param)) {
        return Some(live);
    }
    let saved = session.memory.track(track).ok()?.instrument_param(param);
    Some(saved.map_or(spec.default, |v| v as f32))
}

/// Takes a track off the mixer without deleting it: it keeps its clips and
/// their files but gets no strip, so nothing on it plays, nothing routes
/// into it, it neither records nor monitors, and it no longer counts
/// toward the session's end. [`restore`] brings it back. Nothing is ever
/// removed: this is the one way a track leaves.
///
/// Made of: `ArchiveTrack` through `session::structural`.
pub fn archive(session: &mut Session, track: TrackId) -> Result<()> {
    not_master(session, track, "the master is not archived")?;
    crate::daw::session::structural(session, ArchiveTrack::new(track, true))
}

/// Puts an archived track back on the mixer.
///
/// Made of: `ArchiveTrack` (restoring) through `session::structural`.
pub fn restore(session: &mut Session, track: TrackId) -> Result<()> {
    not_master(session, track, "the master is not archived")?;
    crate::daw::session::structural(session, ArchiveTrack::new(track, false))
}

/// Says which MIDI channel feeds a MIDI track: `Some(0..=15)` for one
/// channel, `None` for all of them. Monitoring plays only that channel's
/// notes and a recording keeps only them; every connected port still
/// counts. State, like `input`; rebuilds, since the monitor synth is
/// built to listen.
///
/// Made of: `TrackState::midi_channel` through `session::set_state`, then
/// `session::changed_structure`.
pub fn midi_channel(session: &mut Session, track: TrackId, channel: Option<u8>) -> Result<()> {
    if session.memory.track(track)?.kind != TrackKind::Midi {
        return Err(SuperbError::InvalidArgument {
            what: "only MIDI tracks take a MIDI channel",
        });
    }
    if channel.is_some_and(|c| c > 15) {
        return Err(SuperbError::InvalidArgument {
            what: "MIDI channels are 0..=15",
        });
    }
    crate::daw::session::set_state(session, |d| {
        d.track_mut(track)?.state.midi_channel = channel;
        Ok(())
    })?;
    crate::daw::session::changed_structure(session)
}

/// Moves a track to `index` among the tracks (0 first). One undo step; the
/// mixer does not care about order, so nothing rebuilds.
///
/// Made of: `MoveTrack` through `session::edit`.
pub fn move_to(session: &mut Session, track: TrackId, index: usize) -> Result<()> {
    not_master(session, track, "the master is not among the tracks")?;
    crate::daw::session::edit(session, MoveTrack::new(track, index))
}

/// Sets a track's display colour as `0xRRGGBB`, or clears it. One undo
/// step; quick changes to one track merge.
///
/// Made of: `set_track_color` through `session::edit`.
pub fn color(session: &mut Session, track: TrackId, color: Option<u32>) -> Result<()> {
    crate::daw::session::edit(session, commands::set_track_color(track, color))
}

/// The master is a track for volume, pan, mute and metering, and nothing
/// else.
fn not_master(session: &Session, track: TrackId, what: &'static str) -> Result<()> {
    if session.memory.is_master(track) {
        return Err(SuperbError::InvalidArgument { what });
    }
    Ok(())
}

/// Renames a track. Quick successive renames of one track are one undo step.
///
/// Made of: push `set_track_name`.
pub fn rename(session: &mut Session, track: TrackId, name: &str) -> Result<()> {
    crate::daw::session::edit(session, commands::set_track_name(track, name))
}

/// Sets a track's or bus's volume: the fader, in dB. Moves within
/// [`Session::COALESCE_WINDOW`] of each other are one undo step, so a
/// fader ride undoes in one go.
///
/// Made of: push `set_track_volume_db` → `StripParams::set_volume_db` on the
/// live strip.
pub fn volume(session: &mut Session, track: TrackId, db: f32) -> Result<()> {
    crate::daw::session::edit(session, commands::set_track_volume_db(track, db))?;
    if let Some(strip) = session.mixer.strip(track) {
        strip.set_volume_db(db);
    }
    Ok(())
}

/// Sets pan, `-1.0` (left) to `1.0` (right). An edit, like volume.
///
/// Made of: push `set_track_pan` → `StripParams::set_pan` on the live strip.
pub fn pan(session: &mut Session, track: TrackId, pan: f32) -> Result<()> {
    crate::daw::session::edit(session, commands::set_track_pan(track, pan))?;
    if let Some(strip) = session.mixer.strip(track) {
        strip.set_pan(pan);
    }
    Ok(())
}

/// Mutes or unmutes. State: saved with the session, heard at the next
/// block, not an undo step.
///
/// Made of: `TrackState::mute` through `session::set_state` →
/// `StripParams::set_mute` on the live strip.
pub fn mute(session: &mut Session, track: TrackId, on: bool) -> Result<()> {
    crate::daw::session::set_state(session, |d| {
        d.track_mut(track)?.state.mute = on;
        Ok(())
    })?;
    if let Some(strip) = session.mixer.strip(track) {
        strip.set_mute(on);
    }
    Ok(())
}

/// Solos or un-solos. While anything is soloed, every other track is
/// silent; buses keep passing what reaches them. State, like mute.
///
/// Made of: `TrackState::solo` through `session::set_state` →
/// `StripParams::set_solo` on the live strip.
pub fn solo(session: &mut Session, track: TrackId, on: bool) -> Result<()> {
    not_master(
        session,
        track,
        "the master is not soloed; it is what solo leaves audible",
    )?;
    crate::daw::session::set_state(session, |d| {
        d.track_mut(track)?.state.solo = on;
        Ok(())
    })?;
    if let Some(strip) = session.mixer.strip(track) {
        strip.set_solo(on);
    }
    Ok(())
}

/// Arms or disarms a track for recording. An armed audio track receives a
/// clip of the captured audio when a recording stops, an armed MIDI track
/// a clip of the notes that arrived meanwhile. State, like mute. Buses
/// are not armed.
///
/// Made of: `TrackState::arm` through `session::set_state`.
pub fn arm(session: &mut Session, track: TrackId, on: bool) -> Result<()> {
    if session.memory.track(track)?.kind == TrackKind::Bus {
        return Err(SuperbError::InvalidArgument {
            what: "buses are not armed for recording",
        });
    }
    crate::daw::session::set_state(session, |d| {
        d.track_mut(track)?.state.arm = on;
        Ok(())
    })
}

/// The audio tracks currently armed, in track order.
pub(crate) fn armed(session: &Session) -> Vec<TrackId> {
    session
        .memory
        .tracks()
        .iter()
        .filter(|t| t.kind != TrackKind::Bus && t.state.arm && !t.state.archived)
        .map(|t| t.id())
        .collect()
}

/// Turns monitoring on or off. A monitoring MIDI track is still a MIDI
/// track: the mixer puts a synth on its strip so notes reaching the
/// engine become audio. A monitoring audio track plays the session's
/// audio input (`devices::input`, feature `devices`) through its strip, on
/// the channel(s) its [`input`] names (the first two when none is set), so
/// you hear yourself while recording. State, saved with the session; it
/// changes the mixer's shape, so it rebuilds. Buses do not monitor.
///
/// Made of: `TrackState::monitor` through `session::set_state` → rebuild
/// (the synth or the input tap is a node in the mixer).
pub fn monitor(session: &mut Session, track: TrackId, on: bool) -> Result<()> {
    if session.memory.track(track)?.kind == TrackKind::Bus {
        return Err(SuperbError::InvalidArgument {
            what: "buses do not monitor",
        });
    }
    crate::daw::session::set_state(session, |d| {
        d.track_mut(track)?.state.monitor = on;
        Ok(())
    })?;
    crate::daw::session::changed_structure(session)
}

/// Chooses which channel(s) of the audio input feed an audio track when it
/// records: `Input::Mono(0)` for the first input, `Input::Stereo(0, 1)` for
/// the first pair, `None` for everything the recording captures. State:
/// saved with the session, not an undo step. `record::start` captures as
/// many channels as the armed tracks' inputs need.
///
/// Made of: `TrackState::input` through `session::set_state`.
pub fn input(session: &mut Session, track: TrackId, input: Option<Input>) -> Result<()> {
    if session.memory.track(track)?.kind != TrackKind::Audio {
        return Err(SuperbError::InvalidArgument {
            what: "only audio tracks take an input",
        });
    }
    crate::daw::session::set_state(session, |d| {
        d.track_mut(track)?.state.input = input;
        Ok(())
    })
}

/// Sends a track's (or bus's) output into `bus`, or back to the master
/// with `None`. Bus chains that would loop are refused.
///
/// Made of: push `SetTrackOutput`; rebuilds the mixer.
pub fn route(session: &mut Session, track: TrackId, bus: Option<TrackId>) -> Result<()> {
    crate::daw::session::structural(session, SetTrackOutput::new(track, bus))
}

/// Reads and resets a track's or bus's peak meter: the loudest sample per
/// channel since the last call, as linear amplitude. `None` before the
/// first rebuild.
///
/// Made of: `StripParams::take_peak` for channels 0 and 1 on the live strip.
pub fn peak(session: &Session, track: TrackId) -> Option<[f32; 2]> {
    let strip = session.mixer.strip(track)?;
    Some([strip.take_peak(0), strip.take_peak(1)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::buffers::PlanarBuffer;
    use crate::audio::{SampleRate, TimePosition};
    use crate::daw::{session, transport};

    #[test]
    fn meters_report_and_reset() {
        let mut session =
            session::create(session::scratch("meters"), SampleRate::HZ_48K, 64).unwrap();
        let vox = add(&mut session, "vox", TrackKind::Audio).unwrap();
        let mut tone = PlanarBuffer::new(2, 4_000);
        tone.fill(0.5);
        session.audio.insert("tone.wav", tone);
        crate::daw::clip::add(&mut session, vox, "tone.wav", TimePosition::ZERO).unwrap();
        assert!(peak(&session, vox).is_none(), "no mixer yet");
        transport::start(&mut session).unwrap();
        assert!(peak(&session, TrackId::from_raw(99)).is_none());
        session::steps::render_blocks(&mut session, 4).unwrap();
        let [l, r] = peak(&session, vox).unwrap();
        assert!(l > 0.3 && r > 0.3, "{l} {r}");
        // Reading resets the hold; nothing rendered since, so zero.
        assert_eq!(peak(&session, vox).unwrap(), [0.0, 0.0]);
    }

    #[test]
    fn an_archived_track_has_no_strip_and_comes_back_whole() {
        use crate::daw::primitives::session::{Memory, TrackSend};
        use crate::daw::{clip, send};
        let mut session =
            session::create(session::scratch("archive"), SampleRate::HZ_48K, 64).unwrap();
        let vox = add(&mut session, "vox", TrackKind::Audio).unwrap();
        let room = add(&mut session, "room", TrackKind::Bus).unwrap();
        let mut tone = PlanarBuffer::new(2, 400);
        tone.fill(0.5);
        session.audio.insert("tone.wav", tone);
        let take = clip::add(&mut session, vox, "tone.wav", TimePosition::ZERO).unwrap();
        let fx = send::add(
            &mut session,
            vox,
            room,
            0.0,
            crate::daw::primitives::mixer::SendTap::PostFader,
        )
        .unwrap();
        arm(&mut session, vox, true).unwrap();
        transport::start(&mut session).unwrap();
        assert!(
            session::steps::render_blocks(&mut session, 2)
                .unwrap()
                .peak()
                > 0.3
        );
        assert_eq!(session.mixer.sends.len(), 1);

        // Archive the bus: the send into it is skipped; the track still plays.
        archive(&mut session, room).unwrap();
        transport::rewind(&mut session).unwrap();
        let out = session::steps::render_blocks(&mut session, 2).unwrap();
        assert!(out.peak() > 0.3);
        assert!(session.mixer.strip(room).is_none());
        assert!(session.mixer.send(fx).is_none());
        assert!(session.memory.track(room).is_ok(), "still in the memory");
        assert!(session.memory.send(fx).is_ok());

        // Archive the track: silent, no strip, not armed, not counted.
        archive(&mut session, vox).unwrap();
        transport::rewind(&mut session).unwrap();
        assert!(session::steps::render_blocks(&mut session, 2)
            .unwrap()
            .is_silent());
        assert!(session.mixer.strip(vox).is_none());
        assert!(armed(&session).is_empty());
        assert_eq!(session.memory.end_position().samples(), 0);
        assert!(session.memory.clip(take).is_ok(), "the clip is still there");
        assert!(session.memory.track(vox).unwrap().state.archived);

        // Restore, and undo, each one step.
        let steps = session.history.undo_len();
        restore(&mut session, vox).unwrap();
        assert_eq!(session.history.undo_len(), steps + 1);
        transport::rewind(&mut session).unwrap();
        assert!(
            session::steps::render_blocks(&mut session, 2)
                .unwrap()
                .peak()
                > 0.3
        );
        assert_eq!(armed(&session), [vox]);
        assert!(session::undo(&mut session).unwrap());
        assert!(session.memory.track(vox).unwrap().state.archived);

        // Archived survives a save.
        let json = session.memory.to_json().unwrap();
        let copy = Memory::from_json(&json).unwrap();
        assert!(copy.track(vox).unwrap().state.archived);
        assert!(!copy.track(vox).unwrap().sends().is_empty());
        let _ = TrackSend::new(room);
    }

    #[test]
    fn the_master_takes_volume_and_mute_and_refuses_the_rest() {
        let mut session =
            session::create(session::scratch("master"), SampleRate::HZ_48K, 64).unwrap();
        let master = session.memory.master().id();
        let vox = add(&mut session, "vox", TrackKind::Audio).unwrap();
        volume(&mut session, master, -6.0).unwrap();
        mute(&mut session, master, true).unwrap();
        pan(&mut session, master, 0.25).unwrap();
        transport::start(&mut session).unwrap();
        session::steps::render_blocks(&mut session, 1).unwrap();
        let strip = session
            .mixer
            .strip(master)
            .expect("the master has a handle");
        assert_eq!(strip.volume_db(), -6.0);
        assert!(strip.is_muted());
        assert!(peak(&session, master).is_some());
        assert!(archive(&mut session, master).is_err());
        assert!(solo(&mut session, master, true).is_err());
        assert!(route(&mut session, master, Some(vox)).is_err());
        assert!(arm(&mut session, master, true).is_err(), "a bus");
        assert!(crate::daw::send::add(
            &mut session,
            vox,
            master,
            -6.0,
            crate::daw::primitives::mixer::SendTap::PostFader
        )
        .is_err());
        // Routing a track "to the master" is the default and stays `None`.
        route(&mut session, vox, Some(master)).unwrap();
        assert_eq!(session.memory.track(vox).unwrap().output(), None);
    }

    #[test]
    fn tracks_move_in_the_order_and_take_a_colour() {
        let mut session =
            session::create(session::scratch("order"), SampleRate::HZ_48K, 64).unwrap();
        let a = add(&mut session, "a", TrackKind::Audio).unwrap();
        let b = add(&mut session, "b", TrackKind::Audio).unwrap();
        let c = add(&mut session, "c", TrackKind::Midi).unwrap();
        let order = |s: &Session| s.memory.tracks().iter().map(|t| t.id()).collect::<Vec<_>>();
        let steps = session.history.undo_len();
        move_to(&mut session, c, 0).unwrap();
        assert_eq!(order(&session), [c, a, b]);
        assert_eq!(session.history.undo_len(), steps + 1);
        assert!(session::undo(&mut session).unwrap());
        assert_eq!(order(&session), [a, b, c]);
        assert!(move_to(&mut session, a, 7).is_err(), "past the end");
        let master = session.memory.master().id();
        assert!(move_to(&mut session, master, 0).is_err());

        color(&mut session, a, Some(0xff8800)).unwrap();
        assert_eq!(session.memory.track(a).unwrap().color, Some(0xff8800));
        color(&mut session, a, None).unwrap();
        assert_eq!(session.memory.track(a).unwrap().color, None);
        assert!(session::undo(&mut session).unwrap());
        assert_eq!(
            session.memory.track(a).unwrap().color,
            None,
            "quick colour changes merged into one step"
        );
    }

    #[test]
    fn a_midi_track_listens_to_one_channel_when_told() {
        let mut session =
            session::create(session::scratch("midich"), SampleRate::HZ_48K, 64).unwrap();
        let keys = add(&mut session, "keys", TrackKind::Midi).unwrap();
        let vox = add(&mut session, "vox", TrackKind::Audio).unwrap();
        assert!(midi_channel(&mut session, vox, Some(0)).is_err());
        assert!(midi_channel(&mut session, keys, Some(16)).is_err());
        monitor(&mut session, keys, true).unwrap();
        midi_channel(&mut session, keys, Some(1)).unwrap();
        assert_eq!(
            session.memory.track(keys).unwrap().state.midi_channel,
            Some(1)
        );
        transport::start(&mut session).unwrap();
        // A note on channel 0 is not for this track; one on channel 1 is.
        crate::daw::midi::play_note(
            &mut session,
            crate::audio::midi::MidiChannel::new(0).unwrap(),
            crate::audio::midi::Pitch::new(60).unwrap(),
            crate::audio::midi::Velocity::new(100).unwrap(),
        )
        .unwrap();
        let other = session::steps::render_blocks(&mut session, 2).unwrap();
        assert!(other.is_silent(), "channel 0 ignored");
        crate::daw::midi::play_note(
            &mut session,
            crate::audio::midi::MidiChannel::new(1).unwrap(),
            crate::audio::midi::Pitch::new(60).unwrap(),
            crate::audio::midi::Velocity::new(100).unwrap(),
        )
        .unwrap();
        let mine = session::steps::render_blocks(&mut session, 2).unwrap();
        assert!(mine.peak() > 0.1, "channel 1 heard");
        crate::daw::midi::release_note(
            &mut session,
            crate::audio::midi::MidiChannel::new(1).unwrap(),
            crate::audio::midi::Pitch::new(60).unwrap(),
        )
        .unwrap();
        midi_channel(&mut session, keys, None).unwrap();
        transport::start(&mut session).unwrap();
        crate::daw::midi::play_note(
            &mut session,
            crate::audio::midi::MidiChannel::new(5).unwrap(),
            crate::audio::midi::Pitch::new(64).unwrap(),
            crate::audio::midi::Velocity::new(100).unwrap(),
        )
        .unwrap();
        let any = session::steps::render_blocks(&mut session, 2).unwrap();
        assert!(any.peak() > 0.1, "all channels again");
    }
}

#[cfg(all(test, feature = "vst3"))]
mod plugin_instrument_tests {
    use super::*;
    use crate::audio::midi::{MidiChannel, MidiMessage, TimestampedMessage};
    use crate::audio::realtime::spsc;
    use crate::audio::{SampleRate, TimePosition};
    use crate::daw::primitives::plugins::vst3;
    use crate::daw::primitives::session::PluginRef;
    use crate::daw::session::steps::render_blocks;
    use crate::daw::{clip, sequence, session, transport};

    /// The exported `Sub` synth, hosted back as a track's instrument.
    fn sub() -> PluginRef {
        let bundle = vst3::test_bundle::sub_bundle();
        PluginRef::from(&vst3::descriptors(&bundle).unwrap()[0])
    }

    #[test]
    fn an_effect_plugin_is_refused_as_an_instrument() {
        let mut set =
            session::create(session::scratch("fx-as-synth"), SampleRate::HZ_48K, 256).unwrap();
        let gain = PluginRef::from(&vst3::descriptors(vst3::test_bundle::bundle()).unwrap()[0]);
        let track = add(&mut set, "Gain", TrackKind::Midi).unwrap();
        let err = instrument(&mut set, track, Instrument::Plugin(gain)).unwrap_err();
        assert!(err.to_string().contains("not an instrument"), "{err}");
        let _ = std::fs::remove_dir_all(&set.folder);
    }

    fn id_of(params: &[ParamInfo], name: &str) -> u32 {
        params.iter().find(|p| p.name == name).unwrap().id.raw()
    }

    #[test]
    fn the_exported_synth_plays_a_clip_as_a_hosted_instrument() {
        let folder = session::scratch("hosted-sub");
        let mut set = session::create(&folder, SampleRate::HZ_48K, 256).unwrap();
        let keys = add(&mut set, "Sub", TrackKind::Midi).unwrap();
        instrument(&mut set, keys, Instrument::Plugin(sub())).unwrap();
        clip::add(
            &mut set,
            keys,
            sequence::notes("C4+E4+G4 - - -", 0.5).unwrap(),
            TimePosition::ZERO,
        )
        .unwrap();
        transport::start(&mut set).unwrap();
        let heard = render_blocks(&mut set, 40).unwrap();
        assert!(heard.peak() > 0.05, "the chord sounds: {}", heard.peak());

        // Its parameters, set like a built-in instrument's, undo included.
        let params = instrument_plugin_params(&mut set, keys).unwrap();
        let names: Vec<&str> = params.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Cutoff", "Release"]);
        let cutoff = id_of(&params, "Cutoff");
        instrument_param(&mut set, keys, cutoff, 500.0).unwrap();
        render_blocks(&mut set, 2).unwrap();
        assert!((instrument_value(&set, keys, cutoff).unwrap() - 500.0).abs() < 0.5);
        session::undo(&mut set).unwrap();
        render_blocks(&mut set, 2).unwrap();
        assert!((instrument_value(&set, keys, cutoff).unwrap() - 1_200.0).abs() < 0.5);
        session::redo(&mut set).unwrap();
        render_blocks(&mut set, 2).unwrap();
        assert!((instrument_value(&set, keys, cutoff).unwrap() - 500.0).abs() < 0.5);

        // Saved with the session: its state in a file of its own, and back
        // when the session is opened again.
        session::save(&mut set).unwrap();
        assert!(session::layout(&set)
            .plugins()
            .join(format!("{}.state", keys.raw()))
            .exists());
        drop(set);
        let mut again = session::open(&folder, 256).unwrap();
        assert!(!again
            .memory
            .track(keys)
            .unwrap()
            .instrument_preset()
            .is_empty());
        transport::start(&mut again).unwrap();
        let heard = render_blocks(&mut again, 40).unwrap();
        assert!(heard.peak() > 0.05, "plays after reopening");
        assert!((instrument_value(&again, keys, cutoff).unwrap() - 500.0).abs() < 0.5);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_device_view_shows_and_sets_a_hosted_instruments_controls() {
        let mut set = session::new().unwrap();
        let keys = add(&mut set, "Sub", TrackKind::Midi).unwrap();
        instrument(&mut set, keys, Instrument::Plugin(sub())).unwrap();
        let devices = crate::daw::state::devices(&mut set, keys).unwrap();
        let labels: Vec<&str> = devices[0]
            .controls
            .iter()
            .map(|c| c.label.as_str())
            .collect();
        assert_eq!(labels, ["Cutoff", "Release"]);
        assert_eq!(devices[0].name, "Sub");
        devices[0].controls[0].set(&mut set, 800.0).unwrap();
        render_blocks(&mut set, 2).unwrap();
        let again = crate::daw::state::devices(&mut set, keys).unwrap();
        assert!((again[0].controls[0].value - 800.0).abs() < 0.5);
        let _ = std::fs::remove_dir_all(&set.folder);
    }

    #[test]
    fn a_hosted_instrument_plays_live_midi_while_its_track_monitors() {
        let folder = session::scratch("hosted-sub-live");
        let mut set = session::create(&folder, SampleRate::HZ_48K, 256).unwrap();
        let keys = add(&mut set, "Sub", TrackKind::Midi).unwrap();
        instrument(&mut set, keys, Instrument::Plugin(sub())).unwrap();
        monitor(&mut set, keys, true).unwrap();
        render_blocks(&mut set, 4).unwrap();
        let (mut tx, rx) = spsc::channel(16);
        let thread = set.audio_thread.as_mut().unwrap();
        thread.engine_mut().set_midi_input(Some(rx));
        let silent = render_blocks(&mut set, 4).unwrap();
        assert_eq!(silent.peak(), 0.0, "nothing played yet");
        let channel = MidiChannel::new(0).unwrap();
        tx.push(TimestampedMessage {
            timestamp_us: 0,
            message: MidiMessage::NoteOn {
                channel,
                note: 60,
                velocity: 100,
            },
        })
        .unwrap();
        let heard = render_blocks(&mut set, 20).unwrap();
        assert!(heard.peak() > 0.05, "the key sounds: {}", heard.peak());
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn changing_and_undoing_a_plugin_instrument_keeps_its_state() {
        let folder = session::scratch("hosted-sub-swap");
        let mut set = session::create(&folder, SampleRate::HZ_48K, 256).unwrap();
        let keys = add(&mut set, "Sub", TrackKind::Midi).unwrap();
        instrument(&mut set, keys, Instrument::Plugin(sub())).unwrap();
        render_blocks(&mut set, 2).unwrap();
        let params = instrument_plugin_params(&mut set, keys).unwrap();
        let release = id_of(&params, "Release");
        instrument_param(&mut set, keys, release, 40.0).unwrap();
        render_blocks(&mut set, 2).unwrap();
        // The same instrument again changes nothing; another replaces it.
        instrument(&mut set, keys, Instrument::Plugin(sub())).unwrap();
        instrument(&mut set, keys, Instrument::Subtractive).unwrap();
        render_blocks(&mut set, 2).unwrap();
        assert!(set.instrument_plugins.is_empty(), "the plugin is let go");
        session::undo(&mut set).unwrap();
        render_blocks(&mut set, 2).unwrap();
        assert!((instrument_value(&set, keys, release).unwrap() - 40.0).abs() < 0.5);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_plugin_that_does_not_load_is_refused_as_an_instrument() {
        let mut set = session::new().unwrap();
        let keys = add(&mut set, "keys", TrackKind::Midi).unwrap();
        let missing = PluginRef {
            format: crate::daw::primitives::plugins::PluginFormat::Vst3,
            path: "/nowhere/Missing.vst3".into(),
            id: "0".repeat(32),
        };
        assert!(instrument(&mut set, keys, Instrument::Plugin(missing)).is_err());
        assert_eq!(set.memory.track(keys).unwrap().instrument(), None);
        let _ = std::fs::remove_dir_all(&set.folder);
    }
}
