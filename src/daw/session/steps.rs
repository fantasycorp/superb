//! The engine side of a session: how the memory becomes the mixer the
//! engine runs, and how to run that engine by hand.
//!
//! [`rebuild`] turns the [`Memory`] into a [`Mixer`] (a strip per track
//! and bus, routing and sends, a node per clip, a synth per monitoring
//! MIDI track) and publishes its graph to the engine, which
//! swaps it in between two blocks without a glitch. The structural flows
//! call it for you. [`render_blocks`] runs the engine when no sound card is
//! attached. The two pieces are public so a program can assemble its own:
//! [`build_mixer`] and [`publish`].
//!
//! ```
//! use superb::audio::buffers::PlanarBuffer;
//! use superb::daw::primitives::session::TrackKind;
//! use superb::daw::primitives::session::commands;
//! use superb::audio::{SampleRate, TimePosition};
//! use superb::daw::{session, track, transport};
//!
//! let folder = std::env::temp_dir().join(format!("superb-steps-example-{}", std::process::id()));
//! let mut session = session::create(&folder, SampleRate::HZ_48K, 64)?;
//! let vox = track::add(&mut session, "vox", TrackKind::Audio)?;
//! let mut tone = PlanarBuffer::new(2, 400);
//! tone.fill(0.5);
//! superb::daw::clip::add(&mut session, vox, tone, TimePosition::ZERO)?;
//! transport::start(&mut session)?;
//! let before = session::steps::render_blocks(&mut session, 2)?;
//! assert!(before.peak() > 0.3);
//! session.memory.track_mut(vox)?.state.mute = true;
//! transport::rewind(&mut session)?;
//! session::steps::rebuild(&mut session)?;
//! let after = session::steps::render_blocks(&mut session, 3)?;
//! assert!(after.channel(0)[150..].iter().all(|&s| s.abs() < 1e-6));
//! track::archive(&mut session, vox)?;
//! transport::rewind(&mut session)?;
//! let gone = session::steps::render_blocks(&mut session, 2)?;
//! assert!(gone.is_silent());
//! assert!(session.mixer.strip(vox).is_none());
//! let _ = std::fs::remove_dir_all(&folder);
//! # Ok::<(), superb::audio::SuperbError>(())
//! ```

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::audio::buffers::gain::db_to_linear;
use crate::audio::buffers::PlanarBuffer;
use crate::audio::graph::nodes::{
    BufferPlayerNode, ClickNode, ClickParams, LiveInputNode, MonoSynthNode, ScheduledNoteEvent,
    ScheduledSynthNode,
};
use crate::audio::graph::MidiPort;
use crate::audio::io::cache::AudioCache;
use crate::audio::io::{EngineCommand, EngineHandle};
use crate::audio::transport::{LoopRange, TempoMap};
use crate::audio::{BeatPosition, Result, SuperbError, TimePosition};
use crate::daw::primitives::mixer::{Mixer, SendParams, StripId, StripParams};
use crate::daw::primitives::plugins::{PluginInstrumentNode, PluginNode};
use crate::daw::primitives::session::Insert;
use crate::daw::primitives::session::{
    Clip, ClipSource, Input, Instrument, Memory, MidiNote, Track, TrackKind,
};
use crate::daw::primitives::{InsertId, SendId, TrackId};
use crate::daw::session::{plugins, InsertParams, MixerHandles, PluginHandle, Session};
use crate::plugin::{InstrumentControls, InstrumentNode, Processor, Subtractive};

/// Rebuilds the mixer from the memory and swaps it into the engine.
///
/// The structural flows call this for you, at once while a device drives
/// the engine and otherwise at the next start or render; call it yourself
/// only to pick the moment.
///
/// The engine's tempo map, loop range and looping switch are set from the
/// memory at the same time, so an opened session, a tempo or meter change
/// and an undone edit all reach the transport.
///
/// A pan law set on a live strip (`StripParams::set_pan_law`) is carried
/// over to the new strip of the same track; it is not saved.
///
/// Made of: `EngineHandle::reclaim` (frees graphs the engine has retired, on
/// this thread) → [`build_mixer`] → `StripParams::set_pan_law` from the strip
/// each track had → [`publish`] →
/// `EngineHandle::send(TempoMap, SetLoop, SetLoopEnabled)` from the memory, and
/// while the audio thread is still in the session, `LiveGraph::apply_pending`
/// so the swap does not wait for a [`render_blocks`]. Afterwards
/// [`Session::mixer`] holds the new strip and send controls.
pub fn rebuild(session: &mut Session) -> Result<()> {
    session.engine.reclaim();
    plugins::begin_build(session);
    let channels = session.channels;
    let (mixer, mut handles, _) = {
        let (slots, instruments, loader, warnings) = (
            &mut session.plugins,
            &mut session.instrument_plugins,
            &mut session.plugin_loader,
            &mut session.warnings,
        );
        build_mixer_placing(
            &session.memory,
            &session.audio,
            channels,
            &mut |what| match what {
                Place::Insert(insert) => plugins::place(slots, loader, insert, channels, warnings),
                Place::Instrument(track) => {
                    plugins::place_instrument(instruments, loader, track, channels, warnings)
                }
            },
        )?
    };
    plugins::finish_build(session, &mut handles);
    // The pan law is set on the live strip and the memory does not hold
    // it, so a strip that was there before keeps the one it had.
    for (track, strip) in &handles.strips {
        if let Some(before) = session.mixer.strip(*track) {
            strip.set_pan_law(before.pan_law());
        }
    }
    if let Err(error) = publish(&mut session.engine, mixer) {
        // The mixer that was not swapped in may hold plugin instances on
        // their way into the engine. They go with it; the next rebuild
        // loads them again from what the memory holds.
        drop(session.engine.editor().replace_draft(Default::default()));
        session.plugins.clear();
        return Err(error);
    }
    session
        .engine
        .send(EngineCommand::TempoMap(session.memory.tempo_map().clone()))?;
    send_loop(session)?;
    session
        .engine
        .send(EngineCommand::SetLoopEnabled(session.memory.looping()))?;
    if let Some(audio_thread) = session.audio_thread.as_mut() {
        // Nothing is pulling audio yet, so nobody would swap the graph in
        // before the next `render_blocks`; do it now so rebuilds never back up.
        audio_thread.engine_mut().processor_mut().apply_pending();
    }
    session.mixer = handles;
    session.needs_rebuild = false;
    Ok(())
}

/// Tells the engine what a loop covers: the session's loop range, or the
/// whole session when none is set. While recording, only a range someone
/// set counts, so a recording can run past the end of the session.
pub(crate) fn send_loop(session: &mut Session) -> Result<()> {
    let memory = &session.memory;
    let whole = || LoopRange::new(TimePosition::ZERO, memory.end_position()).ok();
    let range = match memory.loop_range() {
        None if session.recording.is_none() => whole(),
        set => set,
    };
    session.engine.send(EngineCommand::SetLoop(range))
}

/// Brings the live controls of the mixer built earlier back to the values
/// in the memory, without rebuilding it: strip volume and pan, send
/// levels, the click level, and built-in instrument and effect parameters.
/// Plugin parameters are left to the deferred rebuild, which sends them.
/// Used after an undo or redo whose rebuild is deferred
/// (no device driving the engine), so that what is heard and what is read
/// from the live controls match the memory again.
pub(crate) fn sync_live_values(session: &mut Session) {
    let tracks: Vec<TrackId> = session
        .memory
        .tracks()
        .iter()
        .map(Track::id)
        .chain([session.memory.master().id()])
        .collect();
    for id in tracks {
        let Ok(track) = session.memory.track(id) else {
            continue;
        };
        let (volume, pan) = (track.state.volume_db, track.state.pan);
        if let Some(strip) = session.mixer.strip(id) {
            strip.set_volume_db(volume);
            strip.set_pan(pan);
        }
        let sends: Vec<(SendId, f32)> = track
            .sends()
            .iter()
            .map(|s| (s.id(), s.state.level_db))
            .collect();
        for (send, db) in sends {
            if let Some(live) = session.mixer.send(send) {
                live.set_level_db(db);
            }
        }
        if let (Some(live), Ok(specs)) = (
            session.mixer.instrument(id),
            crate::daw::track::instrument_params(session, id),
        ) {
            let saved = session
                .memory
                .track(id)
                .map(|t| t.instrument_params().to_vec())
                .unwrap_or_default();
            for (i, spec) in specs.iter().enumerate() {
                let value = saved
                    .iter()
                    .find(|(p, _)| *p as usize == i)
                    .map_or(spec.default, |(_, v)| *v as f32);
                live.set(i as u32, value);
            }
        }
        let inserts: Vec<_> = session
            .memory
            .track(id)
            .map(|t| {
                t.inserts()
                    .iter()
                    .map(|i| (i.id(), i.state.params.clone(), i.effect.params()))
                    .collect()
            })
            .unwrap_or_default();
        for (insert, saved, params) in inserts {
            let Some(live) = session.mixer.insert(insert) else {
                continue;
            };
            let fresh = session
                .memory
                .insert(insert)
                .ok()
                .and_then(|i| InsertParams::node(&i.effect, session.channels))
                .map(|(_, p)| p);
            for param in params {
                let value = match saved.iter().find(|(p, _)| *p == param.id()) {
                    Some((_, v)) => Some(*v as f32),
                    None => fresh.as_ref().and_then(|f| f.get(*param)),
                };
                if let Some(value) = value {
                    let _ = live.set(*param, value);
                }
            }
        }
    }
    let level = db_to_linear(session.memory.metronome().level_db);
    session.mixer.click.set_level(level);
}

/// Renders the next `blocks` blocks of audio by ticking the audio thread
/// directly, standing in for the sound card. This is how a program with no
/// audio device (a test, a headless renderer) hears the session; once a
/// device has taken the thread (`devices::output`)
/// it fails with a message saying so.
///
/// Made of: [`rebuild`] when needed → `AudioThread::tick` per block, with
/// [`record::collect`](crate::daw::record::collect) after each while a
/// recording is running.
pub fn render_blocks(session: &mut Session, blocks: usize) -> Result<PlanarBuffer> {
    if session.needs_rebuild {
        rebuild(session)?;
    }
    let block = session.engine.max_frames();
    let audio_thread = session
        .audio_thread
        .as_mut()
        .ok_or(SuperbError::InvalidState {
            why: "the audio thread is running on a device stream",
        })?;
    let mut out = PlanarBuffer::new(session.channels, blocks * block);
    let mut scratch = PlanarBuffer::new(session.channels, block);
    for i in 0..blocks {
        audio_thread.tick(&mut scratch)?;
        out.copy_block_from(i * block, &scratch, block)?;
        if let Some(recording) = session.recording.as_mut() {
            recording.collect();
            recording.gather_midi(&mut session.engine);
        }
    }
    session.engine.reclaim();
    Ok(out)
}

/// Builds a fresh mixer for the memory and returns it with the handles
/// the control side keeps: a strip per track and bus carrying the track's
/// state, each track's output routed where the memory says, each strip's
/// built-in inserts in chain order (bypassed inserts and plugins are left
/// out), a send per send in the memory, a node per audible clip, a synth on every
/// monitoring MIDI track so notes arriving now become audio, and a tap on
/// the engine's live input on every monitoring audio track so you hear
/// what it records.
///
/// The memory's and the mixer's ids are separate namespaces; the handles
/// are keyed by the memory's, so a flow never sees a mixer id.
///
/// Made of: `Mixer::new` → `Mixer::add_track` / `add_bus` per memory
/// track, with `StripParams::set_volume_db` / `set_pan` / `set_mute` /
/// `set_solo` from its state → `Mixer::set_track_output` / `set_bus_output`
/// → `Mixer::add_insert` with a `graph::dynamics` node per built-in insert
/// that is not bypassed, carrying its stored parameters →
/// `Mixer::add_send` per send in the memory → a [`BufferPlayerNode`] (audio
/// held in memory) or [`ScheduledSynthNode`] (MIDI notes through the tempo
/// map) per unmuted clip → a [`MonoSynthNode`] with a MIDI edge per
/// monitoring MIDI track → a [`LiveInputNode`] on the channel(s) its input
/// names per monitoring audio track → a [`ClickNode`] on the master for
/// the metronome.
pub fn build_mixer(
    memory: &Memory,
    cache: &AudioCache,
    channels: usize,
) -> Result<(Mixer, MixerHandles)> {
    build_mixer_with_strips(memory, cache, channels).map(|(mixer, handles, _)| (mixer, handles))
}

/// [`build_mixer`], also saying which strip of the mixer each track and
/// bus of the memory got (the master included), for a caller that reads
/// strip outputs from the graph, such as a stem bounce.
pub(crate) fn build_mixer_with_strips(
    memory: &Memory,
    cache: &AudioCache,
    channels: usize,
) -> Result<(Mixer, MixerHandles, Strips)> {
    build_mixer_placing(memory, cache, channels, &mut |_| None)
}

/// What [`build_mixer_placing`] asks for a plugin node for.
pub(crate) enum Place<'a> {
    /// A plugin insert.
    Insert(&'a Insert),
    /// A MIDI track's plugin instrument.
    Instrument(&'a Track),
}

/// [`build_mixer_with_strips`], asking `place` for the node of every
/// plugin insert and plugin instrument. `None` leaves it out. The
/// session's own rebuild places the running instances; a bounce places
/// copies of them.
pub(crate) fn build_mixer_placing(
    memory: &Memory,
    cache: &AudioCache,
    channels: usize,
    place: &mut dyn FnMut(Place<'_>) -> Option<PluginNode>,
) -> Result<(Mixer, MixerHandles, Strips)> {
    let mut mixer = Mixer::new(channels);
    let strips = add_strips(memory, &mut mixer)?;
    route(memory, &mut mixer, &strips)?;
    let (inserts, plugins) = add_inserts(memory, &mut mixer, &strips, channels, place)?;
    let sends = add_sends(memory, &mut mixer, &strips)?;
    let (instruments, instrument_plugins) = add_instruments(memory, &mut mixer, &strips, place)?;
    add_clip_players(memory, &mut mixer, &strips, cache)?;
    add_monitors(memory, &mut mixer, &strips)?;
    let click = add_click(memory, &mut mixer)?;
    let mut handles = MixerHandles {
        strips: Vec::with_capacity(strips.len()),
        sends,
        inserts,
        plugins,
        click,
        instruments,
        instrument_plugins,
    };
    for (track, strip) in &strips {
        handles.strips.push((*track, strip_params(&mixer, *strip)?));
    }
    Ok((mixer, handles, strips))
}

/// Hands the mixer's graph to the engine, which swaps it in at its
/// next block. The mixer's bookkeeping is consumed; keep the handles
/// from [`build_mixer`] first.
///
/// The swap queue holds two graphs and the audio thread takes one per
/// block, so a burst of edits in one go (three tracks added at once, a
/// template loaded) waits for room, a few blocks at most, instead of
/// failing. After [`SWAP_WAIT`] with no room nothing is applying swaps and
/// the error comes back.
///
/// Made of: `Mixer::into_graph` → `GraphEditor::replace_draft` →
/// `GraphEditor::publish`, retried while the queue is full.
pub fn publish(engine: &mut EngineHandle, mixer: Mixer) -> Result<()> {
    let _ = engine.editor().replace_draft(mixer.into_graph());
    let started = Instant::now();
    loop {
        match engine.editor().publish() {
            Err(SuperbError::CapacityExceeded { .. }) if started.elapsed() < SWAP_WAIT => {
                std::thread::sleep(Duration::from_micros(500));
            }
            result => return result,
        }
    }
}

/// How long [`publish`] waits for the audio thread to make room in the
/// swap queue before giving up.
pub const SWAP_WAIT: Duration = Duration::from_millis(250);

/// Each track in the memory → the strip or bus the mixer got for it, in order.
pub(crate) type Strips = Vec<(TrackId, StripId)>;

fn strip_of(strips: &Strips, track: TrackId) -> Option<StripId> {
    strips.iter().find(|(id, _)| *id == track).map(|(_, s)| *s)
}

fn strip_params(mixer: &Mixer, strip: StripId) -> Result<Arc<StripParams>> {
    match strip {
        StripId::Track(id) => mixer.track_params(id),
        StripId::Bus(id) => mixer.bus_params(id),
    }
}

/// A strip per audio or MIDI track and a bus per bus track, each carrying
/// the track's volume, pan, mute and solo, and the mixer's master bus
/// carrying the master track's. Archived tracks get none, so nothing on
/// them plays and nothing routes into them.
fn add_strips(memory: &Memory, mixer: &mut Mixer) -> Result<Strips> {
    let mut strips = Vec::with_capacity(memory.track_count());
    for track in memory.tracks() {
        if track.state.archived {
            continue;
        }
        let strip = match track.kind {
            TrackKind::Audio | TrackKind::Midi => {
                StripId::Track(mixer.add_track(track.name.clone()))
            }
            TrackKind::Bus => StripId::Bus(mixer.add_bus(track.name.clone())),
        };
        let params = strip_params(mixer, strip)?;
        params.set_volume_db(track.state.volume_db);
        params.set_pan(track.state.pan);
        params.set_mute(track.state.mute);
        params.set_solo(track.state.solo);
        strips.push((track.id(), strip));
    }
    // The master is a track in the memory too: its state drives the
    // mixer's master bus, which every unrouted strip feeds.
    let master = memory.master();
    let bus = mixer.master();
    let params = mixer.bus_params(bus)?;
    params.set_volume_db(master.state.volume_db);
    params.set_pan(master.state.pan);
    params.set_mute(master.state.mute);
    strips.push((master.id(), StripId::Bus(bus)));
    Ok(strips)
}

/// Every strip feeds the bus its track outputs to, or the master.
fn route(memory: &Memory, mixer: &mut Mixer, strips: &Strips) -> Result<()> {
    let master = mixer.master();
    for track in memory.tracks() {
        let Some(strip) = strip_of(strips, track.id()) else {
            continue;
        };
        let into = match track.output().and_then(|bus| strip_of(strips, bus)) {
            Some(StripId::Bus(bus)) => bus,
            _ => master,
        };
        match strip {
            StripId::Track(id) => mixer.set_track_output(id, into)?,
            StripId::Bus(id) => mixer.set_bus_output(id, into)?,
        }
    }
    Ok(())
}

/// What [`add_inserts`] hands back: the live controls of the built-in
/// effects and of the plugins.
type InsertHandles = (Vec<(InsertId, InsertParams)>, Vec<(InsertId, PluginHandle)>);

/// The insert chain of every strip, the master's included, in the memory's
/// order. A built-in effect gets its node, with the parameter values the
/// memory holds on top of the effect's defaults; bypassed, it is left out,
/// so its input passes through. A plugin gets the node `place` gives for
/// it, bypassed or not (its instance has to stay in the mixer to be kept),
/// and is left out when `place` gives none.
fn add_inserts(
    memory: &Memory,
    mixer: &mut Mixer,
    strips: &Strips,
    channels: usize,
    place: &mut dyn FnMut(Place<'_>) -> Option<PluginNode>,
) -> Result<InsertHandles> {
    let mut inserts = Vec::new();
    let mut plugins = Vec::new();
    for track in core::iter::once(memory.master()).chain(memory.tracks()) {
        let Some(strip) = strip_of(strips, track.id()) else {
            continue;
        };
        for insert in track.inserts() {
            if matches!(
                insert.effect,
                crate::daw::primitives::session::Effect::Plugin(_)
            ) {
                let Some(mut node) = place(Place::Insert(insert)) else {
                    continue;
                };
                let bypass = node.bypass_handle();
                if let Some(params) = node.take_param_sender() {
                    plugins.push((insert.id(), PluginHandle { params, bypass }));
                }
                mixer.add_insert(strip, Box::new(node))?;
                continue;
            }
            if insert.state.bypass {
                continue;
            }
            let Some((node, params)) = InsertParams::node(&insert.effect, channels) else {
                continue;
            };
            for (id, value) in &insert.state.params {
                if let Some(param) = crate::daw::primitives::session::EffectParam::from_id(*id) {
                    params.set(param, *value as f32)?;
                }
            }
            mixer.add_insert(strip, node)?;
            inserts.push((insert.id(), params));
        }
    }
    Ok((inserts, plugins))
}

/// A mixer send per send in the memory, at its level, tap and on/off.
fn add_sends(
    memory: &Memory,
    mixer: &mut Mixer,
    strips: &Strips,
) -> Result<Vec<(SendId, Arc<SendParams>)>> {
    let mut sends = Vec::new();
    for track in memory.tracks() {
        let Some(StripId::Track(from)) = strip_of(strips, track.id()) else {
            continue;
        };
        for send in track.sends() {
            let Some(StripId::Bus(into)) = strip_of(strips, send.bus()) else {
                continue;
            };
            let id = mixer.add_send(from, into, db_to_linear(send.state.level_db), send.tap)?;
            let params = mixer.send_params(id)?;
            params.set_enabled(send.state.enabled);
            sends.push((send.id(), params));
        }
    }
    Ok(sends)
}

/// One source node per clip that can sound: a [`BufferPlayerNode`] for
/// audio held in memory (a clip whose audio is missing plays as silence),
/// a [`ScheduledSynthNode`] for MIDI notes converted through the tempo map.
/// Muted, archived and empty clips get nothing.
fn add_clip_players(
    memory: &Memory,
    mixer: &mut Mixer,
    strips: &Strips,
    cache: &AudioCache,
) -> Result<()> {
    let channels = mixer.channels();
    let tempo = memory.tempo_map();
    for track in memory.tracks() {
        let Some(StripId::Track(strip)) = strip_of(strips, track.id()) else {
            continue;
        };
        for clip in track.clips() {
            if clip.state.mute || clip.state.archived {
                continue;
            }
            let node = match &clip.source {
                ClipSource::Empty => continue,
                ClipSource::Audio { key, offset } => {
                    let Some(buffer) = cache.get(key) else {
                        continue;
                    };
                    let mut player = BufferPlayerNode::new(buffer, channels);
                    player.set_region(clip.start(), clip.length(), *offset);
                    player.set_gain_db(clip.state.gain_db);
                    player.set_fades(clip.state.fade_in, clip.state.fade_out);
                    mixer.graph_mut().add_node(Box::new(player))
                }
                ClipSource::Midi { .. } if has_instrument(track) => continue,
                ClipSource::Midi { notes } => {
                    // Clip gain scales note velocities inside `schedule_midi_notes`;
                    // volume, pan and mute stay on the strip.
                    let events = schedule_midi_notes(clip, notes, tempo);
                    let synth = ScheduledSynthNode::new(channels, events);
                    mixer.graph_mut().add_node(Box::new(synth))
                }
            };
            mixer.connect_source(node, strip)?;
        }
    }
    Ok(())
}

/// Whether a track's notes play through an instrument node (built by
/// [`add_instruments`]) rather than the built-in sine synths. A plugin
/// instrument that is missing leaves its track silent rather than falling
/// back to the sine synth.
fn has_instrument(track: &Track) -> bool {
    track.kind == TrackKind::Midi && track.instrument().is_some()
}

/// One instrument node per MIDI track with an instrument, playing the
/// notes of all its unmuted clips (converted through the tempo map) and,
/// while the track monitors, the engine's MIDI input: an
/// [`InstrumentNode`] for the built-in synth, a [`PluginInstrumentNode`]
/// around the node `place` gives for a plugin. The parameters set on the
/// track start a built-in instrument; the live controls of each come
/// back, one per track.
#[allow(clippy::type_complexity)]
fn add_instruments(
    memory: &Memory,
    mixer: &mut Mixer,
    strips: &Strips,
    place: &mut dyn FnMut(Place<'_>) -> Option<PluginNode>,
) -> Result<(
    Vec<(TrackId, Arc<InstrumentControls>)>,
    Vec<(TrackId, PluginHandle)>,
)> {
    let mut controls = Vec::new();
    let mut plugins = Vec::new();
    let channels = mixer.channels();
    let tempo = memory.tempo_map();
    for track in memory.tracks() {
        if !has_instrument(track) {
            continue;
        }
        let Some(StripId::Track(strip)) = strip_of(strips, track.id()) else {
            continue;
        };
        let mut events = Vec::new();
        for clip in track.clips() {
            if clip.state.mute || clip.state.archived {
                continue;
            }
            if let ClipSource::Midi { notes } = &clip.source {
                events.extend_from_slice(&schedule_midi_notes(clip, notes, tempo));
            }
        }
        events.sort_by(|a, b| a.sample.cmp(&b.sample).then_with(|| a.on.cmp(&b.on)));
        if let Some(Instrument::Plugin(_)) = track.instrument() {
            let Some(mut node) = place(Place::Instrument(track)) else {
                continue;
            };
            let bypass = node.bypass_handle();
            if let Some(params) = node.take_param_sender() {
                plugins.push((track.id(), PluginHandle { params, bypass }));
            }
            let node = PluginInstrumentNode::new(node, Arc::from(events))
                .midi_channel(track.state.midi_channel);
            let node = mixer.graph_mut().add_node(Box::new(node));
            mixer.connect_source(node, strip)?;
            if track.state.monitor {
                mixer.graph_mut().connect_midi(MidiPort::External, node)?;
            }
            continue;
        }
        let mut synth = Subtractive::new();
        for (param, value) in track.instrument_params() {
            synth.set_param(*param, *value as f32);
        }
        let live = Arc::new(InstrumentControls::new(&synth));
        controls.push((track.id(), Arc::clone(&live)));
        let node = InstrumentNode::new(Box::new(synth), Arc::from(events), channels)
            .midi_channel(track.state.midi_channel)
            .controls(live);
        let node = mixer.graph_mut().add_node(Box::new(node));
        mixer.connect_source(node, strip)?;
        if track.state.monitor {
            mixer.graph_mut().connect_midi(MidiPort::External, node)?;
        }
    }
    Ok((controls, plugins))
}

/// A [`MonoSynthNode`] fed by the engine's MIDI input on every monitoring
/// MIDI track, so notes you play sound on that track's strip; a
/// [`LiveInputNode`] on every monitoring audio track, playing the
/// channel(s) its input names from the engine's live input.
fn add_monitors(memory: &Memory, mixer: &mut Mixer, strips: &Strips) -> Result<()> {
    let channels = mixer.channels();
    for track in memory.tracks() {
        if !track.state.monitor {
            continue;
        }
        let Some(StripId::Track(strip)) = strip_of(strips, track.id()) else {
            continue;
        };
        match track.kind {
            TrackKind::Midi if has_instrument(track) => {}
            TrackKind::Midi => {
                let synth = mixer.graph_mut().add_node(Box::new(
                    MonoSynthNode::new(channels).midi_channel(track.state.midi_channel),
                ));
                mixer.connect_source(synth, strip)?;
                mixer.graph_mut().connect_midi(MidiPort::External, synth)?;
            }
            TrackKind::Audio => {
                let tap = mixer
                    .graph_mut()
                    .add_node(Box::new(LiveInputNode::new(monitor_taps(
                        track.state.input,
                    ))));
                mixer.connect_source(tap, strip)?;
            }
            TrackKind::Bus => {}
        }
    }
    Ok(())
}

/// The metronome: a [`ClickNode`] on the master bus, with the memory's
/// metronome state as its live controls; its beats and accents follow the
/// engine's tempo map.
fn add_click(memory: &Memory, mixer: &mut Mixer) -> Result<Arc<ClickParams>> {
    let state = memory.metronome();
    let params = Arc::new(ClickParams::new(
        state.enabled,
        db_to_linear(state.level_db),
    ));
    let channels = mixer.channels();
    let node = mixer
        .graph_mut()
        .add_node(Box::new(ClickNode::new(channels, Arc::clone(&params))));
    let master_in = mixer.bus(mixer.master())?.input_node;
    mixer.graph_mut().connect(node, master_in)?;
    Ok(params)
}

/// Which live-input channel feeds each side of a monitoring audio track's
/// strip: a mono input on both sides, a stereo pair as it is, the first
/// two channels when no input is set.
fn monitor_taps(input: Option<Input>) -> [usize; 2] {
    match input {
        None => [0, 1],
        Some(Input::Mono(c)) => [c, c],
        Some(Input::Stereo(l, r)) => [l, r],
    }
}

/// Converts clip-relative MIDI notes into absolute-sample
/// [`ScheduledNoteEvent`]s, clamped to the clip's sample range.
///
/// Note-on/off pairs whose onset falls outside `[clip.start, clip.end)` are
/// dropped. Off events are clamped to the clip end so notes cannot ring
/// past the clip.
pub(crate) fn schedule_midi_notes(
    clip: &Clip,
    notes: &[MidiNote],
    tempo: &TempoMap,
) -> Arc<[ScheduledNoteEvent]> {
    let clip_start = clip.start();
    let clip_end = clip.end();
    let clip_start_beat = tempo.samples_to_beat(clip_start).beats();
    let gain = db_to_linear(clip.state.gain_db);
    let mut events = Vec::with_capacity(notes.len() * 2);

    for n in notes {
        if n.length <= 0.0 {
            continue;
        }
        let on_beat = BeatPosition::new(clip_start_beat + n.beat);
        let off_beat = BeatPosition::new(clip_start_beat + n.beat + n.length);
        let mut on_sample = tempo.beat_to_samples(on_beat);
        let mut off_sample = tempo.beat_to_samples(off_beat);
        if on_sample < clip_start {
            on_sample = clip_start;
        }
        if on_sample >= clip_end {
            continue;
        }
        if off_sample > clip_end {
            off_sample = clip_end;
        }
        if off_sample <= on_sample {
            continue;
        }
        let velocity = ((n.velocity as f32 * gain).round() as u8).clamp(1, 127);
        let channel = n.channel.min(15);
        events.push(ScheduledNoteEvent {
            sample: on_sample.samples(),
            on: true,
            note: n.note,
            velocity,
            channel,
        });
        events.push(ScheduledNoteEvent {
            sample: off_sample.samples(),
            on: false,
            note: n.note,
            velocity: 0,
            channel,
        });
    }

    events.sort_by(|a, b| a.sample.cmp(&b.sample).then_with(|| a.on.cmp(&b.on)));
    Arc::from(events)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::io::{offline, Engine};
    use crate::audio::transport::Transport;
    use crate::audio::{SampleRate, TimeDuration, TimePosition};
    use crate::daw::primitives::session::{TrackKind, TrackSend};
    use crate::daw::track;
    use crate::daw::{session, transport};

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

    fn tone_buffer(frames: usize, value: f32) -> PlanarBuffer {
        let mut b = PlanarBuffer::new(2, frames);
        b.fill(value);
        b
    }

    fn audio_clip(name: &str, start: i64, length: i64) -> Clip {
        Clip::new(
            name,
            TimePosition::from_samples(start),
            TimeDuration::from_samples(length),
            ClipSource::Audio {
                key: "tone.wav".into(),
                offset: TimeDuration::ZERO,
            },
        )
        .unwrap()
    }

    /// Builds a mixer and renders `frames` from `start` offline, the way
    /// `export::bounce` does.
    fn render(
        memory: &Memory,
        cache: &AudioCache,
        start: TimePosition,
        frames: usize,
    ) -> PlanarBuffer {
        let (mixer, _) = build_mixer(memory, cache, 2).unwrap();
        let mut transport = Transport::with_tempo_map(memory.tempo_map().clone());
        transport.seek(start);
        transport.play();
        let mut engine = Engine::new(mixer, transport);
        offline::render(&mut engine, memory.sample_rate(), 64, frames).unwrap()
    }

    /// Level of the last sample of a 400-frame render: ramps have settled.
    fn steady_level(memory: &Memory, cache: &AudioCache) -> f32 {
        render(memory, cache, TimePosition::ZERO, 400).channel(0)[399].abs()
    }

    #[test]
    fn a_structural_edit_is_heard_after_the_rebuild() {
        let (mut session, _) = tone_rig();
        transport::start(&mut session).unwrap();
        let before = render_blocks(&mut session, 2).unwrap();
        assert!(before.peak() > 0.3);
        // Mute the track in the memory directly: mirrored on rebuild.
        let vox = session.memory.tracks()[0].id();
        session.memory.track_mut(vox).unwrap().state.mute = true;
        transport::rewind(&mut session).unwrap();
        rebuild(&mut session).unwrap();
        let after = render_blocks(&mut session, 3).unwrap();
        assert!(after.channel(0)[150..].iter().all(|&s| s.abs() < 1e-6));
        // Archiving the track marks a rebuild; `render_blocks` runs it.
        track::archive(&mut session, vox).unwrap();
        assert!(session.needs_rebuild);
        transport::rewind(&mut session).unwrap();
        let gone = render_blocks(&mut session, 2).unwrap();
        assert!(gone.is_silent());
        assert!(!session.needs_rebuild);
        assert!(session.mixer.strip(vox).is_none());
    }

    #[test]
    fn handles_carry_the_document_state_onto_the_strips_and_sends() {
        let mut memory = Memory::new("demo", R);
        let lead = memory.add_track("lead", TrackKind::Audio);
        let fx = memory.add_track("fx", TrackKind::Bus);
        {
            let state = &mut memory.track_mut(lead).unwrap().state;
            state.volume_db = -6.0;
            state.pan = -0.5;
            state.mute = true;
        }
        let send = memory
            .add_send(lead, TrackSend::new(fx).level_db(-12.0))
            .unwrap();
        memory.send_mut(send).unwrap().state.enabled = false;

        let (mixer, handles) = build_mixer(&memory, &AudioCache::new(), 2).unwrap();
        assert_eq!(
            handles.strips.len(),
            3,
            "one handle per track, bus and master"
        );
        assert_eq!(mixer.tracks().len(), 1);
        assert_eq!(mixer.buses().len(), 2, "fx and the master");
        let strip = handles.strip(lead).unwrap();
        assert!((strip.volume_db() + 6.0).abs() < 1e-6);
        assert!((strip.pan() + 0.5).abs() < 1e-6);
        assert!(strip.is_muted());
        assert!(!handles.strip(fx).unwrap().is_muted());
        let live_send = handles.send(send).unwrap();
        assert!((live_send.level_db() + 12.0).abs() < 1e-4);
        assert!(!live_send.is_enabled());
        assert!(handles.strip(TrackId::from_raw(99)).is_none());
        assert!(handles.send(SendId::from_raw(99)).is_none());
    }

    #[test]
    fn only_unmuted_clips_with_audio_get_a_node() {
        let mut memory = Memory::new("demo", R);
        let vox = memory.add_track("vox", TrackKind::Audio);
        memory
            .add_clip(
                vox,
                Clip::new(
                    "empty",
                    TimePosition::ZERO,
                    TimeDuration::from_samples(100),
                    ClipSource::Empty,
                )
                .unwrap(),
            )
            .unwrap();
        let missing = Clip::new(
            "missing",
            TimePosition::from_samples(100),
            TimeDuration::from_samples(100),
            ClipSource::Audio {
                key: "missing.wav".into(),
                offset: TimeDuration::ZERO,
            },
        )
        .unwrap();
        memory.add_clip(vox, missing).unwrap();
        let mut muted = audio_clip("muted", 200, 100);
        muted.state.mute = true;
        memory.add_clip(vox, muted).unwrap();
        memory
            .add_clip(vox, audio_clip("present", 300, 100))
            .unwrap();
        let mut cache = AudioCache::new();
        cache.insert("tone.wav", tone_buffer(100, 0.5));

        let (mixer, _) = build_mixer(&memory, &cache, 2).unwrap();
        assert_eq!(
            mixer.graph().node_count(),
            6,
            "master pair + click + track pair + one player"
        );
    }

    #[test]
    fn an_audio_clip_plays_in_its_place() {
        let mut memory = Memory::new("demo", R);
        let track = memory.add_track("vox", TrackKind::Audio);
        memory
            .add_clip(track, audio_clip("take", 100, 200))
            .unwrap();
        let mut cache = AudioCache::new();
        cache.insert("tone.wav", tone_buffer(200, 0.25));

        let audio = render(&memory, &cache, TimePosition::ZERO, 400);
        assert_eq!(audio.frames(), 400);
        assert!(
            audio.channel(0)[..100].iter().all(|&s| s == 0.0),
            "silence before"
        );
        // The exact level depends on the constant-power pan law (−3 dB at
        // centre), so only check that the clip is clearly audible.
        let peak = audio.channel(0)[100..300]
            .iter()
            .fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak > 0.05, "peak {peak}");
        assert!(
            audio.channel(0)[300..].iter().all(|&s| s.abs() < 1e-6),
            "silence after"
        );
    }

    #[test]
    fn a_midi_clip_plays_through_the_scheduled_synth() {
        let mut memory = Memory::new("demo", R);
        let track = memory.add_track("keys", TrackKind::Midi);
        let notes = vec![MidiNote {
            beat: 0.0,
            length: 0.25,
            note: 69,
            velocity: 127,
            channel: 0,
        }];
        // 0.25 beat at 120 bpm = 0.125 s = 6000 samples at 48 kHz
        let clip = Clip::new(
            "n",
            TimePosition::ZERO,
            TimeDuration::from_samples(12_000),
            ClipSource::Midi { notes },
        )
        .unwrap();
        memory.add_clip(track, clip).unwrap();

        let audio = render(&memory, &AudioCache::new(), TimePosition::ZERO, 12_000);
        assert!(audio.peak() > 0.2, "peak {}", audio.peak());
        let tail = &audio.channel(0)[7000..];
        assert!(tail.iter().all(|&s| s.abs() < 1e-5), "tail not silent");
    }

    #[test]
    fn routing_and_sends_follow_the_document() {
        let mut memory = Memory::new("routing", R);
        let vox = memory.add_track("vox", TrackKind::Audio);
        memory.add_clip(vox, audio_clip("take", 0, 400)).unwrap();
        let mut cache = AudioCache::new();
        cache.insert("tone.wav", tone_buffer(400, 0.5));
        let direct = steady_level(&memory, &cache);
        assert!(direct > 0.1, "direct {direct}");

        // Through a bus at -6.02 dB: half the level.
        let sub = memory.add_track("sub", TrackKind::Bus);
        memory.track_mut(sub).unwrap().state.volume_db = -6.0206;
        memory.set_track_output(vox, Some(sub)).unwrap();
        let through_bus = steady_level(&memory, &cache);
        assert!(
            (through_bus - direct * 0.5).abs() < 1e-3,
            "bus {through_bus} vs direct {direct}"
        );

        // Plus a unity post-fader send into a second bus: 1.5×.
        let fx = memory.add_track("fx", TrackKind::Bus);
        let send = memory.add_send(vox, TrackSend::new(fx)).unwrap();
        let with_send = steady_level(&memory, &cache);
        assert!(
            (with_send - direct * 1.5).abs() < 1e-3,
            "send {with_send} vs direct {direct}"
        );

        // A send that is off adds nothing; a muted bus is silent.
        memory.send_mut(send).unwrap().state.enabled = false;
        assert!((steady_level(&memory, &cache) - through_bus).abs() < 1e-3);
        memory.send_mut(send).unwrap().state.enabled = true;
        memory.track_mut(fx).unwrap().state.mute = true;
        assert!((steady_level(&memory, &cache) - through_bus).abs() < 1e-3);

        // A bus chain, and a pre-fader send ignores the track fader.
        let room = memory.add_track("room", TrackKind::Bus);
        memory.set_track_output(sub, Some(room)).unwrap();
        memory.track_mut(room).unwrap().state.volume_db = -6.0206;
        assert!((steady_level(&memory, &cache) - direct * 0.25).abs() < 1e-3);
        memory.track_mut(fx).unwrap().state.mute = false;
        memory.send_mut(send).unwrap().tap = crate::daw::primitives::mixer::SendTap::PreFader;
        memory.track_mut(vox).unwrap().state.volume_db = -100.0;
        // The pre-fader tap skips the track's fader and its constant-power
        // pan law; the bus's balance law is unity at centre, so the raw tone
        // comes through at 0.5.
        let pre = steady_level(&memory, &cache);
        assert!(
            (pre - 0.5).abs() < 1e-2,
            "only the pre-fader send is heard: {pre}"
        );
        let (mixer, handles) = build_mixer(&memory, &cache, 2).unwrap();
        assert_eq!(mixer.sends().len(), 1);
        assert_eq!(handles.sends.len(), 1);
    }

    #[test]
    fn monitoring_midi_tracks_get_a_synth() {
        let mut session = session::create(session::scratch("keys"), R, 64).unwrap();
        let keys = track::add(&mut session, "keys", TrackKind::Midi).unwrap();
        transport::start(&mut session).unwrap();
        let (mixer, _) = build_mixer(&session.memory, &session.audio, 2).unwrap();
        assert_eq!(
            mixer.graph().node_count(),
            5,
            "master pair + click + track pair, no synth"
        );
        session.memory.track_mut(keys).unwrap().state.monitor = true;
        let (mixer, _) = build_mixer(&session.memory, &session.audio, 2).unwrap();
        assert_eq!(mixer.graph().node_count(), 6, "plus the live synth");
        assert_eq!(mixer.graph().midi_edges().len(), 1);
    }

    #[test]
    fn schedule_midi_clamps_to_clip_and_sorts() {
        let clip = Clip::new(
            "n",
            TimePosition::from_samples(1000),
            TimeDuration::from_samples(5000),
            ClipSource::Empty,
        )
        .unwrap();
        let tempo = TempoMap::new(R, 120.0);
        // One beat at 120 bpm is 24 000 samples: clamped to the clip end.
        let notes = [MidiNote {
            beat: 0.0,
            length: 1.0,
            note: 60,
            velocity: 80,
            channel: 0,
        }];
        let events = schedule_midi_notes(&clip, &notes, &tempo);
        assert_eq!(events.len(), 2);
        assert!(events[0].on);
        assert_eq!(events[0].sample, 1000);
        assert!(!events[1].on);
        assert_eq!(events[1].sample, 6000);
    }

    #[test]
    fn render_blocks_fails_once_the_loop_has_left() {
        let (mut session, _) = tone_rig();
        session.audio_thread = None;
        assert!(matches!(
            render_blocks(&mut session, 1),
            Err(SuperbError::InvalidState { .. })
        ));
    }

    #[test]
    fn monitoring_audio_tracks_hear_the_live_input_on_their_strip() {
        use crate::audio::io::capture::capture_queue;
        use crate::audio::io::{EngineCommand, LiveInput};
        let mut session = session::create(session::scratch("monitor"), R, 64).unwrap();
        let vox = track::add(&mut session, "vox", TrackKind::Audio).unwrap();
        track::input(&mut session, vox, Some(Input::Mono(1))).unwrap();
        track::monitor(&mut session, vox, true).unwrap();
        let (mixer, _) = build_mixer(&session.memory, &session.audio, 2).unwrap();
        assert_eq!(
            mixer.graph().node_count(),
            6,
            "master pair + click + strip pair + the input tap"
        );
        assert_eq!(monitor_taps(None), [0, 1]);
        assert_eq!(monitor_taps(Some(Input::Stereo(2, 3))), [2, 3]);

        // Feed the engine's live input the way `devices::input` does.
        let (mut mic, blocks) = capture_queue(2, 64, 8).unwrap();
        session
            .engine
            .send(EngineCommand::LiveInput(Some(
                LiveInput::new(blocks, 2, 64).unwrap(),
            )))
            .unwrap();
        let mut block = PlanarBuffer::new(2, 64);
        block.channel_mut(1).fill(0.5); // the voice is on the second channel
        for i in 0..4 {
            assert!(mic.push(&block, i));
        }
        // Monitoring works with the transport stopped.
        let heard = render_blocks(&mut session, 2).unwrap();
        assert!(
            heard.channel(0)[100].abs() > 0.2 && heard.channel(1)[100].abs() > 0.2,
            "input channel 1 on both sides: {} {}",
            heard.channel(0)[100],
            heard.channel(1)[100]
        );
        track::monitor(&mut session, vox, false).unwrap();
        for i in 0..4 {
            assert!(mic.push(&block, i));
        }
        assert!(render_blocks(&mut session, 2).unwrap().is_silent());
    }

    #[test]
    fn a_burst_of_rebuilds_waits_for_the_swap_queue_while_a_device_drives() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        let mut session = session::create(session::scratch("burst"), R, 64).unwrap();
        // "A device": the audio thread leaves the session and ticks on its own.
        let mut audio = session.audio_thread.take().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let ticker = std::thread::spawn(move || {
            let mut out = crate::audio::buffers::PlanarBuffer::new(2, 64);
            while !flag.load(Ordering::Acquire) {
                audio.tick(&mut out).unwrap();
                std::thread::sleep(Duration::from_millis(1));
            }
            audio
        });
        // Six rebuilds in a row: the queue holds two, the rest wait a block.
        for i in 0..6 {
            track::add(&mut session, &format!("t{i}"), TrackKind::Audio).unwrap();
            rebuild(&mut session).unwrap_or_else(|e| panic!("rebuild {i}: {e}"));
        }
        assert_eq!(session.mixer.strips.len(), 7, "six tracks and the master");
        stop.store(true, Ordering::Release);
        let audio = ticker.join().unwrap();
        drop(audio);
        // With nothing applying swaps the wait gives up with the error.
        let mut failed = false;
        for _ in 0..4 {
            if rebuild(&mut session).is_err() {
                failed = true;
                break;
            }
        }
        assert!(failed, "no audio thread: the queue stays full");
    }

    #[test]
    fn a_rebuild_keeps_the_pan_law_of_a_strip() {
        use crate::daw::primitives::mixer::PanLaw;
        let (mut session, vox) = tone_rig();
        rebuild(&mut session).unwrap();
        let strip = session.mixer.strip(vox).unwrap();
        assert_eq!(strip.pan_law(), PanLaw::ConstantPower);
        strip.set_pan_law(PanLaw::Balance);
        track::add(&mut session, "gtr", TrackKind::Audio).unwrap();
        rebuild(&mut session).unwrap();
        assert_eq!(
            session.mixer.strip(vox).unwrap().pan_law(),
            PanLaw::Balance,
            "a structural edit does not put the default back"
        );
    }

    #[test]
    fn midi_notes_follow_a_tempo_ramp() {
        use crate::audio::transport::TempoChange;
        let mut session = session::create(session::scratch("ramp-midi"), R, 64).unwrap();
        session::tempo_change(
            &mut session,
            BeatPosition::ZERO,
            Some(TempoChange::Ramp(120.0)),
        )
        .unwrap();
        session::tempo_change(
            &mut session,
            BeatPosition::new(8.0),
            Some(TempoChange::Step(60.0)),
        )
        .unwrap();
        let keys = track::add(&mut session, "keys", TrackKind::Midi).unwrap();
        let note = |beat: f64| MidiNote {
            beat,
            length: 0.5,
            note: 60,
            velocity: 100,
            channel: 0,
        };
        let id = crate::daw::clip::add(
            &mut session,
            keys,
            vec![note(0.0), note(4.0), note(7.0)],
            TimePosition::ZERO,
        )
        .unwrap();
        let map = session.memory.tempo_map();
        let clip = session.memory.clip(id).unwrap();
        let ClipSource::Midi { notes } = &clip.source else {
            panic!("a MIDI clip");
        };
        let ons: Vec<i64> = schedule_midi_notes(clip, notes, map)
            .iter()
            .filter(|e| e.on)
            .map(|e| e.sample)
            .collect();
        let at = |beat: f64| map.beat_to_samples(BeatPosition::new(beat)).samples();
        assert_eq!(ons, [at(0.0), at(4.0), at(7.0)]);
        // Slowing down: beat 4 comes later than it would at a steady 120.
        assert!(at(4.0) > 4 * 24_000);
        assert_eq!(
            clip.end().samples(),
            at(7.5),
            "the clip ends with its last note"
        );
    }
}
