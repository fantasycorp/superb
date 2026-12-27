//! The session: the one thing you open, edit and play.
//!
//! A [`Session`] holds its [`Memory`] (tracks, clips, routing, tempo: what
//! gets saved), the undo history, the audio clips play and the running
//! engine. The functions
//! here create, open and save it and edit its memory with undo. Every
//! edit goes through the history, so [`undo`] and [`redo`] always work and
//! `session.history.is_clean()` tells whether anything changed since the
//! last save. Edits that change what the mixer
//! has to look like (tracks, clips, routing) rebuild it for you: at once
//! while a device is playing, otherwise at the next start.
//!
//! A session is a folder from the moment it is created: `memory.json`
//! beside an `audio/` folder of WAV files, which clips refer to by relative
//! path. Recordings are written there as they stop.
//!
//! Made of `superb::primitives::session` (the memory and its commands),
//! `superb::primitives::undo` (the history), `superb::primitives::io::wav`
//! (the files) and the engine side in [`steps`]. Each function below lists
//! the primitive calls it makes.
//!
//! ```
//! use superb::primitives::buffers::PlanarBuffer;
//! use superb::primitives::session::TrackKind;
//! use superb::primitives::{SampleRate, TimeDuration, TimePosition};
//! use superb::{clip, session, track};
//!
//! let folder = std::env::temp_dir().join(format!(
//!     "superb-session-example-{}",
//!     std::process::id()
//! ));
//! let mut session = session::create(&folder, SampleRate::HZ_48K, 64)?;
//! assert!(session.history.is_clean());
//! let vox = track::add(&mut session, "vox", TrackKind::Audio)?;
//! track::rename(&mut session, vox, "vocals")?;
//! assert_eq!(session.memory.track(vox).unwrap().name, "vocals");
//! session
//!     .audio
//!     .insert("audio/vox 1.wav", PlanarBuffer::new(2, 50));
//! let id = clip::add(
//!     &mut session,
//!     vox,
//!     "audio/vox 1.wav",
//!     TimePosition::from_samples(100),
//! )?;
//! assert_eq!(session.memory.clip(id).unwrap().name, "vox 1");
//! assert_eq!(
//!     session.memory.clip(id).unwrap().length(),
//!     TimeDuration::from_samples(50)
//! );
//! clip::move_to(&mut session, id, vox, TimePosition::from_samples(200))?;
//! clip::move_to(&mut session, id, vox, TimePosition::from_samples(300))?;
//! session.history.seal();
//! assert!(session::undo(&mut session)?);
//! assert_eq!(session.memory.clip(id).unwrap().start().samples(), 100);
//! assert!(session::redo(&mut session)?);
//! assert_eq!(session.memory.clip(id).unwrap().start().samples(), 300);
//! let _ = std::fs::remove_dir_all(&folder);
//! # Ok::<(), superb::primitives::SuperbError>(())
//! ```

pub(crate) mod folder;
pub mod plugins;
pub mod steps;
pub(crate) mod warnings;

pub use folder::{Layout, Root};
pub use warnings::{Warning, WARNINGS_KEPT};

use std::path::{Path, PathBuf};

use crate::primitives::io::EngineCommand;
use crate::primitives::progress;
use crate::primitives::session::commands::{RemoveTempo, SetLoopRange, SetMeter, SetTempo};
use crate::primitives::session::{ClipSource, Memory};
use crate::primitives::transport::{LoopRange, TempoChange};
use crate::primitives::undo::Command;
use crate::primitives::AudioKey;
use crate::primitives::{
    BeatPosition, Progress, Result, SampleRate, SuperbError, TimeSignature, TrackId,
};

use std::sync::Arc;

use crate::primitives::graph::dynamics::{
    Compressor, CompressorParams, DeEsser, DeEsserParams, Gate, GateParams, Leveler, LevelerParams,
    Limiter, LimiterParams,
};
use crate::primitives::graph::nodes::ClickParams;
use crate::primitives::graph::Node;
use crate::primitives::io::cache::AudioCache;
use crate::primitives::io::{AudioThread, Engine, EngineHandle};
use crate::primitives::mixer::{SendParams, StripParams};
use crate::primitives::session::{Effect, EffectParam};
use crate::primitives::undo::UndoStack;
use crate::primitives::{InsertId, SendId};

/// A session: the memory you edit plus everything needed to play it.
///
/// Plain record, public fields, constructors only. Every flow function
/// takes `&mut Session`; reach into any field and call a primitive directly
/// when a flow does not do exactly what you want.
pub struct Session {
    /// The memory: tracks, clips, markers, routing, tempo.
    pub memory: Memory,
    /// Undo history for `memory`. Every flow edit pushes through this
    /// stack, so every edit is reversible. Consecutive edits of the same
    /// control (a fader, a knob, a clip being dragged) merge into one step
    /// while they arrive within [`Session::COALESCE_WINDOW`] of each other; a
    /// pause starts a new step. Call `history.seal()` to end a step sooner
    /// (on mouse up, say).
    pub history: UndoStack<Memory>,
    /// Audio held in memory, keyed by the path clips refer to, relative to
    /// the session folder (`audio/vox 1.wav`).
    pub audio: AudioCache,
    /// The folder the session lives in: `memory.json` and the `audio/`
    /// folder of recordings are inside. Set when the session is created or
    /// opened; recordings are written there as they stop.
    pub folder: PathBuf,
    /// Control handle to the engine: commands, graph swaps, position.
    pub engine: EngineHandle,
    /// The engine's audio side. Present until a device takes it
    /// (`devices::output`, feature `devices`); while present,
    /// [`steps::render_blocks`] ticks it by hand.
    pub audio_thread: Option<AudioThread>,
    /// The live controls of the mixer built by the last [`steps::rebuild`]:
    /// one per strip and send, keyed by the memory's ids.
    pub mixer: MixerHandles,
    /// The recording in progress, if any.
    pub recording: Option<crate::record::Recording>,
    /// Channels per strip and at the output: 2, stereo. Change it before
    /// the first rebuild if you need another width.
    pub channels: usize,
    /// Set by every edit that changes the mixer's structure while no device
    /// is driving the engine; the next `transport::start` or
    /// `steps::render_blocks` rebuilds and clears it. With a device attached
    /// the edit rebuilds at once instead.
    pub(crate) needs_rebuild: bool,
    /// The device output, once `devices::output` started one: the audio
    /// thread lives inside it until `devices::close_output`.
    #[cfg(feature = "devices")]
    pub output: Option<crate::primitives::io::LiveOutput>,
    /// The audio input, once `devices::input` opened it: what monitoring
    /// audio tracks hear and device recordings capture.
    #[cfg(feature = "devices")]
    pub input: Option<crate::devices::AudioInput>,
    /// Hardware MIDI inputs connected so far. Dropping one disconnects it.
    #[cfg(feature = "midi-io")]
    pub midi_inputs: Vec<crate::primitives::midi::input::MidiInputBridge>,
    /// Where state is kept, once [`state_file`] named a file; `None` means
    /// state is not saved.
    pub state_file: Option<PathBuf>,
    /// Whether the log has been told that state is not being saved.
    pub(crate) state_warned: bool,
    /// What the application has not yet been told; [`warnings`] hands it over.
    pub(crate) warnings: warnings::Warnings,
    /// The plugin inserts that have been asked for: each loaded, or the
    /// reason it is missing. A plugin is loaded when its insert is added,
    /// or at the first rebuild after the session is opened.
    pub plugins: Vec<(InsertId, plugins::PluginSlot)>,
    /// The plugin instruments tracks play through: each loaded, or the
    /// reason it is missing. Loaded when the track takes it, or at the first
    /// rebuild after the session is opened.
    pub instrument_plugins: Vec<plugins::InstrumentSlot>,
    /// What turns a plugin reference into an instance; CLAP by default
    /// ([`plugins::default_loader`]).
    pub plugin_loader: plugins::PluginLoader,
}

impl Session {
    /// How long a pause between two edits of the same control turns them
    /// into separate undo steps.
    pub const COALESCE_WINDOW: core::time::Duration = core::time::Duration::from_millis(500);

    /// Whether the next start rebuilds; for tests of what rebuilds.
    #[cfg(test)]
    pub(crate) fn needs_rebuild_for_test(&self) -> bool {
        self.needs_rebuild
    }

    /// A stereo session around `memory` living in `folder`, with an engine
    /// that renders blocks of at most `block_size` frames at the memory's
    /// sample rate. Records the folder and touches nothing on disk;
    /// [`create`] and [`open`] do.
    pub fn new(memory: Memory, folder: impl Into<PathBuf>, block_size: usize) -> Result<Session> {
        let bpm = memory
            .tempo_map()
            .tempo_at(crate::primitives::BeatPosition::ZERO);
        let (engine, audio_thread) = Engine::live(memory.sample_rate(), block_size, bpm)?;
        let mut history = UndoStack::new();
        history.set_coalesce_window(Some(Self::COALESCE_WINDOW));
        Ok(Session {
            memory,
            history,
            audio: AudioCache::new(),
            folder: folder.into(),
            engine,
            audio_thread: Some(audio_thread),
            mixer: MixerHandles::default(),
            recording: None,
            channels: 2,
            needs_rebuild: true,
            #[cfg(feature = "devices")]
            output: None,
            #[cfg(feature = "devices")]
            input: None,
            #[cfg(feature = "midi-io")]
            midi_inputs: Vec::new(),
            state_file: None,
            state_warned: false,
            warnings: warnings::Warnings::default(),
            plugins: Vec::new(),
            instrument_plugins: Vec::new(),
            plugin_loader: plugins::default_loader(),
        })
    }
}

impl core::fmt::Debug for Session {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Session")
            .field("memory", &self.memory.name())
            .field("tracks", &self.memory.track_count())
            .field("undo_steps", &self.history.undo_len())
            .field("audio", &self.audio.len())
            .field("folder", &self.folder)
            .field("engine", &self.engine)
            .field("audio_thread", &self.audio_thread.is_some())
            .field("recording", &self.recording.is_some())
            .field("channels", &self.channels)
            .field("needs_rebuild", &self.needs_rebuild)
            .finish()
    }
}

/// The live controls of the mixer the engine is running, keyed by the
/// track or send each was built for.
///
/// Filled by every [`steps::rebuild`]. The `Mixer` itself becomes the graph
/// the engine runs; what the control side keeps are these handles, whose
/// atomics the audio thread reads every block, so a change made through
/// them is heard at the next block. Handles from before a rebuild are
/// stale: look them up again.
#[derive(Debug, Default)]
pub struct MixerHandles {
    /// A track or bus in the memory → its strip: volume, pan, mute, solo,
    /// pan law and the peak meter.
    pub strips: Vec<(TrackId, Arc<StripParams>)>,
    /// A send in the memory → its level and on/off.
    pub sends: Vec<(SendId, Arc<SendParams>)>,
    /// An insert in the memory → the live controls of its effect. Bypassed
    /// inserts and plugins have none: they are not in the mixer.
    pub inserts: Vec<(InsertId, InsertParams)>,
    /// A plugin insert in the mixer → its parameter queue and its bypass.
    pub plugins: Vec<(InsertId, PluginHandle)>,
    /// The metronome's click on the master: on/off, level, count-in.
    pub click: Arc<ClickParams>,
    /// A MIDI track's built-in instrument → its live parameters.
    pub instruments: Vec<(TrackId, Arc<crate::dsp::InstrumentControls>)>,
    /// A MIDI track's plugin instrument in the mixer → its parameter queue
    /// and its bypass.
    pub instrument_plugins: Vec<(TrackId, PluginHandle)>,
}

/// The live controls of one plugin in the mixer.
#[derive(Debug)]
pub struct PluginHandle {
    /// Parameter changes for the plugin, applied at the start of its next
    /// block.
    pub params:
        crate::primitives::realtime::spsc::Producer<crate::primitives::plugins::ParamChange>,
    /// While set, the plugin is not run and its input passes through.
    pub bypass: Arc<core::sync::atomic::AtomicBool>,
}

impl MixerHandles {
    /// The live strip of a track or bus.
    pub fn strip(&self, track: TrackId) -> Option<&Arc<StripParams>> {
        self.strips
            .iter()
            .find(|(id, _)| *id == track)
            .map(|(_, p)| p)
    }

    /// The live parameters of a track's instrument, if it is in the mixer.
    pub fn instrument(&self, track: TrackId) -> Option<&Arc<crate::dsp::InstrumentControls>> {
        self.instruments
            .iter()
            .find(|(id, _)| *id == track)
            .map(|(_, c)| c)
    }

    /// The live controls of a send.
    pub fn send(&self, send: SendId) -> Option<&Arc<SendParams>> {
        self.sends
            .iter()
            .find(|(id, _)| *id == send)
            .map(|(_, p)| p)
    }

    /// The live controls of a track's plugin instrument, if it is in the
    /// mixer.
    pub fn instrument_plugin(&self, track: TrackId) -> Option<&PluginHandle> {
        self.instrument_plugins
            .iter()
            .find(|(id, _)| *id == track)
            .map(|(_, p)| p)
    }

    /// Mutable access to a track's plugin instrument controls.
    pub fn instrument_plugin_mut(&mut self, track: TrackId) -> Option<&mut PluginHandle> {
        self.instrument_plugins
            .iter_mut()
            .find(|(id, _)| *id == track)
            .map(|(_, p)| p)
    }

    /// The live controls of a plugin insert, if it is in the mixer.
    pub fn plugin(&self, insert: InsertId) -> Option<&PluginHandle> {
        self.plugins
            .iter()
            .find(|(id, _)| *id == insert)
            .map(|(_, p)| p)
    }

    /// The live controls of a plugin insert, to push a parameter change.
    pub fn plugin_mut(&mut self, insert: InsertId) -> Option<&mut PluginHandle> {
        self.plugins
            .iter_mut()
            .find(|(id, _)| *id == insert)
            .map(|(_, p)| p)
    }

    /// The live controls of an insert, if it is in the mixer.
    pub fn insert(&self, insert: InsertId) -> Option<&InsertParams> {
        self.inserts
            .iter()
            .find(|(id, _)| *id == insert)
            .map(|(_, p)| p)
    }
}

/// The live controls of one built-in effect in the mixer: the atomics its
/// node reads on the audio thread, so a value set here is heard at the
/// next block.
#[derive(Clone, Debug)]
pub enum InsertParams {
    /// A compressor's controls.
    Compressor(Arc<CompressorParams>),
    /// A limiter's controls.
    Limiter(Arc<LimiterParams>),
    /// A gate's controls.
    Gate(Arc<GateParams>),
    /// A de-esser's controls.
    DeEsser(Arc<DeEsserParams>),
    /// A leveler's controls.
    Leveler(Arc<LevelerParams>),
}

impl InsertParams {
    /// The node and the controls for a built-in `effect` at its defaults:
    /// a compressor at -18 dB and 4:1, a limiter under -1 dBTP, a gate at
    /// -40 dB, a de-esser at 6 kHz and -20 dB, a leveler toward -18 dB.
    /// `None` for a plugin.
    pub(crate) fn node(effect: &Effect, channels: usize) -> Option<(Box<dyn Node>, InsertParams)> {
        Some(match effect {
            Effect::Compressor => {
                let params = Arc::new(CompressorParams::new(-18.0, 4.0));
                (
                    Box::new(Compressor::new(channels, params.clone())) as Box<dyn Node>,
                    InsertParams::Compressor(params),
                )
            }
            Effect::Limiter => {
                let params = Arc::new(LimiterParams::new(-1.0));
                (
                    Box::new(Limiter::new(channels, params.clone())),
                    InsertParams::Limiter(params),
                )
            }
            Effect::Gate => {
                let params = Arc::new(GateParams::new(-40.0));
                (
                    Box::new(Gate::new(channels, params.clone())),
                    InsertParams::Gate(params),
                )
            }
            Effect::DeEsser => {
                let params = Arc::new(DeEsserParams::new(6_000.0, -20.0));
                (
                    Box::new(DeEsser::new(channels, params.clone())),
                    InsertParams::DeEsser(params),
                )
            }
            Effect::Leveler => {
                let params = Arc::new(LevelerParams::new(-18.0));
                (
                    Box::new(Leveler::new(channels, params.clone())),
                    InsertParams::Leveler(params),
                )
            }
            Effect::Plugin(_) => return None,
        })
    }

    /// The running effect's value of `param`, if it has one.
    pub fn get(&self, param: EffectParam) -> Option<f32> {
        use EffectParam::*;
        Some(match (self, param) {
            (InsertParams::Compressor(p), Threshold) => p.threshold_db(),
            (InsertParams::Compressor(p), Ratio) => p.ratio(),
            (InsertParams::Compressor(p), Attack) => p.attack_ms(),
            (InsertParams::Compressor(p), Release) => p.release_ms(),
            (InsertParams::Compressor(p), Knee) => p.knee_db(),
            (InsertParams::Compressor(p), Makeup) => p.makeup_db(),
            (InsertParams::Limiter(p), Ceiling) => p.ceiling_db(),
            (InsertParams::Limiter(p), Release) => p.release_ms(),
            (InsertParams::Gate(p), Threshold) => p.threshold_db(),
            (InsertParams::Gate(p), Ratio) => p.ratio(),
            (InsertParams::Gate(p), Attack) => p.attack_ms(),
            (InsertParams::Gate(p), Hold) => p.hold_ms(),
            (InsertParams::Gate(p), Release) => p.release_ms(),
            (InsertParams::Gate(p), Range) => p.range_db(),
            (InsertParams::DeEsser(p), Frequency) => p.frequency_hz(),
            (InsertParams::DeEsser(p), Threshold) => p.threshold_db(),
            (InsertParams::DeEsser(p), Ratio) => p.ratio(),
            (InsertParams::Leveler(p), Target) => p.target_db(),
            (InsertParams::Leveler(p), Range) => p.range_db(),
            (InsertParams::Leveler(p), Speed) => p.speed_db_per_s(),
            (InsertParams::Leveler(p), Floor) => p.floor_db(),
            _ => return None,
        })
    }

    /// Sets one parameter on the running effect. Fails if the effect has
    /// no such parameter.
    pub fn set(&self, param: EffectParam, value: f32) -> Result<()> {
        use EffectParam::*;
        match (self, param) {
            (InsertParams::Compressor(p), Threshold) => p.set_threshold_db(value),
            (InsertParams::Compressor(p), Ratio) => p.set_ratio(value),
            (InsertParams::Compressor(p), Attack) => p.set_attack_ms(value),
            (InsertParams::Compressor(p), Release) => p.set_release_ms(value),
            (InsertParams::Compressor(p), Knee) => p.set_knee_db(value),
            (InsertParams::Compressor(p), Makeup) => p.set_makeup_db(value),
            (InsertParams::Limiter(p), Ceiling) => p.set_ceiling_db(value),
            (InsertParams::Limiter(p), Release) => p.set_release_ms(value),
            (InsertParams::Gate(p), Threshold) => p.set_threshold_db(value),
            (InsertParams::Gate(p), Ratio) => p.set_ratio(value),
            (InsertParams::Gate(p), Attack) => p.set_attack_ms(value),
            (InsertParams::Gate(p), Hold) => p.set_hold_ms(value),
            (InsertParams::Gate(p), Release) => p.set_release_ms(value),
            (InsertParams::Gate(p), Range) => p.set_range_db(value),
            (InsertParams::DeEsser(p), Frequency) => p.set_frequency_hz(value),
            (InsertParams::DeEsser(p), Threshold) => p.set_threshold_db(value),
            (InsertParams::DeEsser(p), Ratio) => p.set_ratio(value),
            (InsertParams::Leveler(p), Target) => p.set_target_db(value),
            (InsertParams::Leveler(p), Range) => p.set_range_db(value),
            (InsertParams::Leveler(p), Speed) => p.set_speed_db_per_s(value),
            (InsertParams::Leveler(p), Floor) => p.set_floor_db(value),
            _ => {
                return Err(SuperbError::InvalidArgument {
                    what: "the effect has no such parameter",
                })
            }
        }
        Ok(())
    }

    /// How much the effect was turning the signal down at the end of the
    /// last block, in dB, for a gain-reduction meter. Zero or more, except
    /// a leveler that is turning the signal up, which reads below zero.
    pub fn reduction_db(&self) -> f32 {
        match self {
            InsertParams::Compressor(p) => p.reduction_db(),
            InsertParams::Limiter(p) => p.reduction_db(),
            InsertParams::Gate(p) => p.reduction_db(),
            InsertParams::DeEsser(p) => p.reduction_db(),
            InsertParams::Leveler(p) => -p.gain_db(),
        }
    }
}

/// Starts a new, empty session at 120 bpm in 4/4 in `folder`, which is
/// created with the folders of its [`Layout`] (`audio/`, `plugins/`,
/// `bounces/`, `stems/`) and given its `memory.json` at once, so it can be opened from
/// here on. The session is named after the folder. Under the default
/// [`Root`] that is `session::create(Root::default().folder("My Show"),
/// ..)`, which makes `~/superb/My Show/`.
///
/// Never overwrites: a folder that already holds a session (a `memory.json`)
/// is refused, before anything is made or written, with a
/// [`SuperbError::Io`] of kind `AlreadyExists` naming that file. Open the
/// session with [`open`] or choose another folder.
///
/// Made of: `Layout::memory` checked first → `create_dir_all` per folder of
/// the [`Layout`] → `Memory::new` → `Session::new` → `Memory::save`.
pub fn create(
    folder: impl AsRef<Path>,
    sample_rate: SampleRate,
    block_size: usize,
) -> Result<Session> {
    let folder = folder.as_ref();
    let layout = Layout::new(folder);
    if layout.memory().exists() {
        return Err(SuperbError::Io {
            action: "create",
            path: Some(layout.memory()),
            kind: std::io::ErrorKind::AlreadyExists,
            reason: "a session is already here; create never overwrites one, so open it or choose another folder"
                .into(),
        });
    }
    let name = folder
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "session".into());
    for dir in [
        layout.audio(),
        layout.plugins(),
        layout.bounces(),
        layout.stems(),
    ] {
        std::fs::create_dir_all(&dir).map_err(|e| SuperbError::io("create", &dir, &e))?;
    }
    let session = Session::new(Memory::new(name, sample_rate), folder, block_size)?;
    session.memory.save(folder.join(folder::MEMORY_FILE))?;
    log::info!(
        "{}: created; state (mute, solo, arm, monitor, input, MIDI channel, clip mute, send on/off, looping, click, count-in, playhead) is not saved until session::state_file names a file",
        folder.display()
    );
    Ok(session)
}

/// Opens a session folder written by [`save`]: reads `memory.json`,
/// loads every WAV file the clips refer to into [`Session::audio`], and
/// reads what each plugin saved of itself from `plugins/`. A file
/// that is missing or at another sample rate is left out, and its clip
/// plays as silence. The undo history starts empty and clean. Recordings
/// a crash left unfinished are noted in the log, not placed:
/// [`record::recover`](crate::record::recover) does that.
///
/// Made of: `Memory::load` → `Session::new` → `wav::read` per audio clip →
/// `fs::read` per plugin state file →
/// [`record::unfinished`](crate::record::unfinished).
pub fn open(folder: impl AsRef<Path>, block_size: usize) -> Result<Session> {
    let folder = folder.as_ref();
    let memory = Memory::load(folder.join(folder::MEMORY_FILE))?;
    let mut session = Session::new(memory, folder, block_size)?;
    folder::load_audio(&mut session, folder);
    folder::load_plugin_state(&mut session, folder);
    log::info!(
        "{}: opened; state (mute, solo, arm, monitor, input, MIDI channel, clip mute, send on/off, looping, click, count-in, playhead) is not saved until session::state_file names a file",
        folder.display()
    );
    let unfinished = crate::record::unfinished(&session);
    if !unfinished.is_empty() {
        log::warn!(
            "{}: {} recording(s) a crash left unfinished ({}); record::recover places them",
            folder.display(),
            unfinished.len(),
            unfinished
                .iter()
                .map(|k| k.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        );
        session
            .warnings
            .push(Warning::UnfinishedRecordings { keys: unfinished });
    }
    Ok(session)
}

/// Where each part of the session lives inside its folder: `memory.json`,
/// `state.json`, `audio/`, `plugins/`, `bounces/`, `stems/<name>/`.
///
/// Made of: [`Layout::new`] on [`Session::folder`].
pub fn layout(session: &Session) -> Layout {
    Layout::new(&session.folder)
}

/// Saves the session into its folder: the memory as `memory.json`, after
/// writing any audio a clip refers to that is not on disk yet (recordings
/// already are). Each plugin is asked for its state as it is now, which
/// goes to a file of its own (`plugins/<insert id>.state`), and whatever a
/// plugin changed itself since [`plugin::changes`](crate::plugin::changes)
/// was last asked is taken into the memory first. The history remembers
/// this state as saved (`session.history.is_clean()`).
///
/// Made of: `wav::write` per audio clip not yet on disk →
/// `PluginControl::save_state` per loaded plugin → `fs::write` per plugin
/// state → `MemorySnapshot` as JSON → `UndoStack::mark_clean`.
pub fn save(session: &mut Session) -> Result<()> {
    let folder = session.folder.clone();
    std::fs::create_dir_all(&folder).map_err(|e| SuperbError::io("create", &folder, &e))?;
    folder::write_missing_audio(session, &folder)?;
    plugins::hear(session);
    plugins::store_state(session, None);
    plugins::store_instrument_state(session, None);
    folder::write_memory(session, &folder)?;
    session.history.mark_clean();
    if session.state_file.is_none() {
        log::info!(
            "{}: memory.json saved; state not saved, no state file named (session::state_file)",
            folder.display()
        );
    }
    write_state(session)
}

/// What [`import_audio`] brought in: the key a clip refers to the audio
/// by, and what the file was, so an application can say "44.1 kHz,
/// 24-bit, stereo, resampled". Whatever the file was, the session stores
/// it as 32-bit float at its own rate.
#[derive(Clone, Debug, PartialEq)]
pub struct Imported {
    /// `audio/<name>.wav`: the key a clip refers to the audio by.
    pub key: AudioKey,
    /// The file's own sample rate.
    pub source_rate: SampleRate,
    /// The file's own bits per sample when it has a fixed depth (16, 24,
    /// 32); `None` for lossy codecs such as MP3 and AAC, which have none.
    pub source_bits: Option<u32>,
    /// Channels.
    pub channels: usize,
    /// Frames as stored, at the session's rate.
    pub frames: usize,
    /// The session's rate, which the stored audio is at.
    pub stored_rate: SampleRate,
    /// Whether the audio was resampled from `source_rate` to `stored_rate`.
    pub resampled: bool,
}

impl From<&Imported> for ClipSource {
    /// The imported audio, played from its start.
    fn from(imported: &Imported) -> Self {
        (&imported.key).into()
    }
}

impl From<Imported> for ClipSource {
    fn from(imported: Imported) -> Self {
        imported.key.into()
    }
}

impl core::fmt::Display for Imported {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}: {} Hz", self.key.display(), self.source_rate.hz())?;
        match self.source_bits {
            Some(bits) => write!(f, ", {bits}-bit")?,
            None => write!(f, ", lossy")?,
        }
        write!(f, ", {} channel(s)", self.channels)?;
        if self.resampled {
            write!(f, ", resampled to {} Hz", self.stored_rate.hz())?;
        }
        write!(f, ", stored as 32-bit float")
    }
}

/// Brings an audio file into the session and says what it was. With the
/// `files` feature any format symphonia decodes is read (WAV, AIFF, FLAC,
/// ALAC, MP3, AAC in MP4 or M4A, Ogg Vorbis, CAF, Matroska) and resampled
/// to the session's rate when it differs; without it, a WAV already at the
/// session's rate. The audio is written into the folder as 32-bit float at
/// the session's rate, `audio/<name>.wav` (`<name> 2.wav` when that is
/// taken), and kept in memory; hand what this returns to `clip::add` to
/// place it.
/// Not an edit: the file joins the folder and stays, placing it is the
/// undo step.
///
/// With a [`Progress`], an import counts two steps (reading the file,
/// decoded and resampled; writing it into the folder) and stops with
/// [`SuperbError::Cancelled`] when cancelled before it writes. The file is
/// written through a temporary file beside it, so the folder holds the
/// whole import or nothing of it.
///
/// Made of: `io::files::decode` → `AudioFile::resampled_to` (or
/// `io::wav::read_with_format`) → `Progress::check` → `folder::free_key` →
/// `folder::write_audio` → `AudioCache::insert`.
pub fn import_audio(
    session: &mut Session,
    file: impl AsRef<Path>,
    progress: Option<&Progress>,
) -> Result<Imported> {
    let file = file.as_ref();
    progress::start(progress, 2);
    progress::check(progress)?;
    let rate = session.memory.sample_rate();
    let (audio, source_rate, source_bits) = read_audio(file, rate)?;
    progress::advance(progress, 1);
    progress::check(progress)?;
    let resampled = source_rate != rate;
    if resampled {
        log::info!(
            "{}: resampled from {} Hz to the session's {} Hz",
            file.display(),
            source_rate.hz(),
            rate.hz()
        );
    }
    let stem = file
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "audio".into());
    let key = folder::free_key(session, &stem);
    folder::write_audio(&session.folder, &key, &audio, rate)?;
    progress::advance(progress, 1);
    let (channels, frames) = (audio.channels(), audio.frames());
    session.audio.insert(key.clone(), audio);
    Ok(Imported {
        key,
        source_rate,
        source_bits,
        channels,
        frames,
        stored_rate: rate,
        resampled,
    })
}

/// A file's audio at the session's rate, with the rate and depth it had.
#[cfg(feature = "files")]
fn read_audio(
    file: &Path,
    rate: SampleRate,
) -> Result<(
    crate::primitives::buffers::PlanarBuffer,
    SampleRate,
    Option<u32>,
)> {
    let decoded = crate::primitives::io::files::decode(file)?;
    let (source_rate, bits) = (decoded.sample_rate, decoded.bits_per_sample);
    Ok((decoded.resampled_to(rate)?.buffer, source_rate, bits))
}

/// A WAV file's audio, which has to be at the session's rate already.
#[cfg(not(feature = "files"))]
fn read_audio(
    file: &Path,
    rate: SampleRate,
) -> Result<(
    crate::primitives::buffers::PlanarBuffer,
    SampleRate,
    Option<u32>,
)> {
    let (audio, file_rate, format) = crate::primitives::io::wav::read_with_format(file)?;
    if file_rate != rate {
        return Err(SuperbError::Unsupported(format!("{} is at {} Hz and the session at {} Hz; the `files` feature resamples and reads other formats",
            file.display(),
            file_rate.hz(),
            rate.hz()
        )));
    }
    Ok((audio, file_rate, Some(format.bits())))
}

/// Says where state is kept, or that it is not. State (a track's mute,
/// solo, arm, monitor and input, a clip's mute, a send's on/off, looping,
/// the click and its count-in, the playhead) is never written into
/// `memory.json`: until an application names a file here, a session opens
/// with all of it off. With a path, the file is read now if it exists (its
/// state lands on the memory, the mixer and the engine) and rewritten
/// after every state change and every [`save`], with the playhead. `None`
/// stops writing; the file stays.
///
/// Made of: `Memory::load_state` → `Memory::apply_state` →
/// `EngineHandle::send(SetLoopEnabled, Seek)` → `session::changed_structure`;
/// then `Memory::save_state` from `session::set_state` and [`save`].
pub fn state_file(session: &mut Session, path: Option<PathBuf>) -> Result<()> {
    session.state_file = path.clone();
    match path {
        Some(path) if path.exists() => {
            let state = Memory::load_state(&path)?;
            session.memory.apply_state(&state)?;
            session
                .engine
                .send(EngineCommand::SetLoopEnabled(session.memory.looping()))?;
            session
                .engine
                .send(EngineCommand::Seek(session.memory.playhead()))?;
            session
                .mixer
                .click
                .set_enabled(session.memory.metronome().enabled);
            changed_structure(session)
        }
        // A new file: what the session has now, so the file exists from here.
        Some(_) => write_state(session),
        None => Ok(()),
    }
}

/// What the session wants the application to know, oldest first, since
/// this was last asked: a clip's audio that did not load on [`open`],
/// recordings a crash left unfinished, state changed with no state file
/// named, a plugin that did not load or refused its saved state, a
/// recording [`record::recover`](crate::record::recover) left where it was.
/// Each is also written to the log. The session keeps the last
/// [`WARNINGS_KEPT`] (64); when more arrive before they are asked for, the
/// oldest go and a [`Warning::Dropped`] comes first saying how many.
///
/// Made of: draining the session's warning queue.
pub fn warnings(session: &mut Session) -> Vec<Warning> {
    session.warnings.take()
}

/// Writes the state file, if one is named, with where the playhead is.
pub(crate) fn write_state(session: &mut Session) -> Result<()> {
    let Some(path) = session.state_file.clone() else {
        return Ok(());
    };
    let playhead = session.engine.position();
    session.memory.set_playhead(playhead);
    session.memory.save_state(path)
}

/// A new session in a fresh folder under the system temp directory, at
/// 48 kHz with 256-frame blocks: the quickest way to start, for a sketch or
/// an example. Use [`create`] to choose where it is saved.
///
/// ```
/// let mut set = superb::session::new()?;
/// assert_eq!(set.memory.track_count(), 0);
/// let _ = std::fs::remove_dir_all(&set.folder);
/// # Ok::<(), superb::primitives::SuperbError>(())
/// ```
///
/// Made of: [`create`] in `temp_dir()/superb/Untitled-<process>-<n>`.
pub fn new() -> Result<Session> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let root = std::env::temp_dir().join("superb");
    loop {
        let folder = root.join(format!(
            "Untitled-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        // Process ids come round again: a sketch an earlier process with
        // this id left behind keeps its folder, and this one takes the next.
        if !folder.exists() {
            return create(folder, SampleRate::HZ_48K, 256);
        }
    }
}

/// A fresh folder under the system temp directory for a test session.
#[cfg(test)]
pub(crate) fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    std::env::temp_dir().join("superb-tests").join(format!(
        "{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ))
}

/// Sets the memory's tempo at the start. Consecutive changes are one undo
/// step. A ramp that begins at the start ([`tempo_change`] at beat zero
/// with [`TempoChange::Ramp`]) stays a ramp: this moves where it begins.
/// MIDI clips are scheduled through the tempo map, so the mixer rebuilds,
/// and the rebuild hands the engine the new map.
///
/// Made of: `SetTempo` at beat 0 (`ramped` when the start already ramps)
/// through `session::structural`.
pub fn tempo(session: &mut Session, bpm: f64) -> Result<()> {
    let ramps = session
        .memory
        .tempo_map()
        .tempo_points()
        .first()
        .is_some_and(|start| start.ramp);
    let command = SetTempo::new(BeatPosition::ZERO, bpm);
    structural(session, if ramps { command.ramped() } else { command })
}

/// Adds a tempo change at `beat`, or removes the one there (`None`).
/// `TempoChange::Step(bpm)` holds that tempo until the next change;
/// `TempoChange::Ramp(bpm)` starts there and glides to the tempo of the
/// next change, so a ramp is two changes: where it begins and where it
/// arrives. Beat zero takes a change like any other beat, which is how a
/// session begins with a ramp; it cannot be removed. Changes to the same
/// beat coalesce. The click, MIDI clips and the bar and beat grid all
/// follow. Rebuilds the mixer, which hands the engine the new map.
///
/// Made of: `SetTempo` (`ramped` for a ramp) or `RemoveTempo` through
/// `session::structural`.
pub fn tempo_change(
    session: &mut Session,
    beat: BeatPosition,
    change: Option<TempoChange>,
) -> Result<()> {
    match change {
        Some(TempoChange::Step(bpm)) => structural(session, SetTempo::new(beat, bpm)),
        Some(TempoChange::Ramp(bpm)) => structural(session, SetTempo::new(beat, bpm).ramped()),
        None => structural(session, RemoveTempo::new(beat)),
    }
}

/// Sets the meter (time signature) from `bar` on (`Some`), or removes the
/// change at that bar (`None`); bar 1 always has a meter. Beats stay
/// quarter notes whatever the signature, as in Logic and Cubase; the
/// click ticks on the notated beat. Rebuilds the mixer, which hands the
/// engine the new map.
///
/// Made of: `SetMeter` through `session::structural`.
pub fn meter_change(
    session: &mut Session,
    bar: u32,
    signature: Option<TimeSignature>,
) -> Result<()> {
    structural(session, SetMeter::new(bar, signature))
}

/// Sets or clears the loop range in the memory and on the running engine.
/// Turn looping on with [`transport::looping`](crate::transport::looping),
/// which covers the whole session while no range is set.
///
/// Made of: push `SetLoopRange` → `EngineHandle::send(SetLoop)`.
pub fn loop_range(session: &mut Session, range: Option<LoopRange>) -> Result<()> {
    edit(session, SetLoopRange::new(range))?;
    steps::send_loop(session)
}

/// Reverts the last edit. Returns `false` if there was nothing to undo.
///
/// Made of: `UndoStack::undo`; the mixer is marked for a rebuild because the
/// undone edit may have been structural.
pub fn undo(session: &mut Session) -> Result<bool> {
    let done = session.history.undo(&mut session.memory)?;
    if done {
        changed_structure(session)?;
        if session.needs_rebuild {
            // The rebuild waits for the next start or render, but the
            // mixer built earlier still holds the values from before the
            // undo: bring its live controls back to what the memory says.
            steps::sync_live_values(session);
        }
    }
    Ok(done)
}

/// Re-applies the last undone edit.
///
/// Made of: `UndoStack::redo`, then the same rebuild marking as [`undo`].
pub fn redo(session: &mut Session) -> Result<bool> {
    let done = session.history.redo(&mut session.memory)?;
    if done {
        changed_structure(session)?;
        if session.needs_rebuild {
            // The rebuild waits for the next start or render, but the
            // mixer built earlier still holds the values from before the
            // undo: bring its live controls back to what the memory says.
            steps::sync_live_values(session);
        }
    }
    Ok(done)
}

/// Pushes an edit that does not change the mixer's structure.
pub(crate) fn edit(session: &mut Session, command: impl Command<Memory>) -> Result<()> {
    session.history.push(&mut session.memory, command)
}

/// Pushes an edit that changes what the mixer must look like.
pub(crate) fn structural(session: &mut Session, command: impl Command<Memory>) -> Result<()> {
    edit(session, command)?;
    changed_structure(session)
}

/// Records that the mixer has to change shape. While a device is driving
/// the engine the mixer is rebuilt right away, so the change is heard
/// within a block; otherwise the rebuild waits for the next
/// [`transport::start`](crate::transport::start) or
/// [`steps::render_blocks`], which is cheaper when many edits arrive at
/// once (opening a file, say).
pub(crate) fn changed_structure(session: &mut Session) -> Result<()> {
    session.needs_rebuild = true;
    #[cfg(feature = "devices")]
    if session.output.is_some() {
        steps::rebuild(session)?;
    }
    Ok(())
}

/// Changes state (mute, solo, arm, monitor, input, clip mute, send on/off,
/// insert bypass, looping, the click, count-in) on the memory. State is not an edit: it
/// never enters the undo history and does not make the session unsaved;
/// it is written to the state file at once, if [`state_file`] named one.
pub(crate) fn set_state(
    session: &mut Session,
    flip: impl FnOnce(&mut Memory) -> Result<()>,
) -> Result<()> {
    flip(&mut session.memory)?;
    session
        .memory
        .touch(Some(crate::primitives::session::Area::State));
    if session.state_file.is_none() && !session.state_warned {
        session.state_warned = true;
        log::warn!(
            "{}: state changed with no state file named; it will not survive reopening the session (session::state_file)",
            session.folder.display()
        );
        session.warnings.push(Warning::StateNotSaved);
    }
    write_state(session)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::buffers::PlanarBuffer;
    use crate::primitives::session::commands;
    use crate::primitives::session::Revisions;
    use crate::primitives::session::{MidiNote, TrackKind};
    use crate::primitives::{TimeDuration, TimePosition};
    use crate::{clip, track};
    use core::time::Duration;

    const R: SampleRate = SampleRate::HZ_48K;

    #[test]
    fn a_new_session_passes_over_a_folder_left_behind() {
        let first = new().unwrap();
        let name = first.folder.file_name().unwrap().to_str().unwrap();
        let (stem, n) = name.rsplit_once('-').unwrap();
        let n: usize = n.parse().unwrap();
        // What an earlier process with this id would have left: other tests
        // may take numbers meanwhile, so leave a run of them.
        let left: Vec<_> = (n + 1..n + 200)
            .map(|k| first.folder.with_file_name(format!("{stem}-{k}")))
            .filter(|dir| std::fs::create_dir(dir).is_ok())
            .collect();
        let second = new().unwrap();
        assert!(!left.contains(&second.folder));
        for dir in left.iter().chain([&first.folder, &second.folder]) {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn create_edit_undo_redo() {
        let mut session = create(scratch("demo"), R, 64).unwrap();
        assert!(session.history.is_clean());
        assert!(session.needs_rebuild, "a fresh session has no mixer yet");
        session.needs_rebuild = false;

        let vox = track::add(&mut session, "vox", TrackKind::Audio).unwrap();
        assert!(session.needs_rebuild);
        track::rename(&mut session, vox, "vocals").unwrap();
        assert_eq!(session.memory.track(vox).unwrap().name, "vocals");
        session
            .audio
            .insert("takes/take 1.wav", PlanarBuffer::new(2, 50));
        let clip = clip::add(
            &mut session,
            vox,
            "takes/take 1.wav",
            TimePosition::from_samples(100),
        )
        .unwrap();
        assert_eq!(session.memory.clip(clip).unwrap().name, "take 1");
        assert_eq!(
            session.memory.clip(clip).unwrap().length(),
            TimeDuration::from_samples(50)
        );
        clip::move_to(&mut session, clip, vox, TimePosition::from_samples(200)).unwrap();
        clip::move_to(&mut session, clip, vox, TimePosition::from_samples(300)).unwrap();
        session.history.seal(); // "mouse up"; a pause would do the same
        let marker = crate::marker::add(&mut session, "verse", TimePosition::ZERO).unwrap();
        tempo(&mut session, 90.0).unwrap();
        assert_eq!(
            session.history.undo_len(),
            6,
            "the drag coalesced into one step"
        );
        assert!(!session.history.is_clean());

        assert!(undo(&mut session).unwrap()); // tempo
        assert!(undo(&mut session).unwrap()); // marker
        assert!(session.memory.marker(marker).is_err());
        assert!(undo(&mut session).unwrap()); // whole drag
        assert_eq!(session.memory.clip(clip).unwrap().start().samples(), 100);
        assert!(redo(&mut session).unwrap());
        assert_eq!(session.memory.clip(clip).unwrap().start().samples(), 300);
        clip::archive(&mut session, clip).unwrap();
        assert!(session.memory.clip(clip).unwrap().state.archived);
        track::archive(&mut session, vox).unwrap();
        assert!(session.memory.track(vox).unwrap().state.archived);
        while undo(&mut session).unwrap() {}
        assert!(
            session.memory.track(vox).is_err(),
            "back to the empty memory"
        );
        assert!(!undo(&mut session).unwrap());
        assert!(session.history.is_clean());
    }

    #[test]
    fn a_pause_between_edits_starts_a_new_undo_step() {
        use std::time::Instant;
        let mut session = create(scratch("demo"), R, 64).unwrap();
        let vox = track::add(&mut session, "vox", TrackKind::Audio).unwrap();
        let steps = session.history.undo_len();
        let t0 = Instant::now();
        // Three moves in quick succession: one step.
        for (i, db) in [-1.0, -2.0, -3.0].iter().enumerate() {
            session
                .history
                .push_at(
                    &mut session.memory,
                    Box::new(commands::set_track_volume_db(vox, *db)),
                    t0 + Duration::from_millis(50 * i as u64),
                )
                .unwrap();
        }
        assert_eq!(session.history.undo_len(), steps + 1);
        // A move after a pause longer than the window: a new step.
        session
            .history
            .push_at(
                &mut session.memory,
                Box::new(commands::set_track_volume_db(vox, -4.0)),
                t0 + Session::COALESCE_WINDOW + Duration::from_secs(1),
            )
            .unwrap();
        assert_eq!(session.history.undo_len(), steps + 2);
        assert!(undo(&mut session).unwrap());
        assert_eq!(session.memory.track(vox).unwrap().state.volume_db, -3.0);
    }

    #[test]
    fn midi_clips_and_loop_range() {
        let mut session = create(scratch("demo"), R, 64).unwrap();
        let keys = track::add(&mut session, "keys", TrackKind::Midi).unwrap();
        let notes = vec![MidiNote {
            beat: 0.0,
            length: 1.0,
            note: 60,
            velocity: 100,
            channel: 0,
        }];
        let clip = clip::add(&mut session, keys, notes.clone(), TimePosition::ZERO).unwrap();
        assert!(matches!(
            session.memory.clip(clip).unwrap().source,
            ClipSource::Midi { .. }
        ));
        let range = LoopRange::new(TimePosition::ZERO, TimePosition::from_samples(1_000)).unwrap();
        loop_range(&mut session, Some(range)).unwrap();
        assert_eq!(session.memory.loop_range(), Some(range));
        // The engine received the range too: apply it on the audio side.
        session.audio_thread.as_mut().unwrap().apply_commands();
        assert_eq!(
            session
                .audio_thread
                .as_ref()
                .unwrap()
                .engine()
                .transport()
                .loop_range(),
            Some(range)
        );
        undo(&mut session).unwrap();
        assert_eq!(session.memory.loop_range(), None);
        // Bus tracks refuse clips; the error comes back and nothing is recorded.
        let bus = track::add(&mut session, "bus", TrackKind::Bus).unwrap();
        let before = session.history.undo_len();
        assert!(clip::add(&mut session, bus, notes, TimePosition::ZERO).is_err());
        assert_eq!(session.history.undo_len(), before);
    }

    #[test]
    fn create_refuses_a_folder_that_already_holds_a_session() {
        let dir = scratch("exists");
        let mut first = create(&dir, R, 64).unwrap();
        track::add(&mut first, "vox", TrackKind::Audio).unwrap();
        save(&mut first).unwrap();
        let before = std::fs::read(dir.join("memory.json")).unwrap();

        let error = create(&dir, SampleRate::CD, 128).unwrap_err();
        assert!(
            matches!(
                &error,
                SuperbError::Io { action: "create", path: Some(path), kind: std::io::ErrorKind::AlreadyExists, .. }
                    if path == &dir.join("memory.json")
            ),
            "{error:?}"
        );
        assert_eq!(
            std::fs::read(dir.join("memory.json")).unwrap(),
            before,
            "the saved memory is untouched"
        );
        // And what was saved still opens, with its track.
        let again = open(&dir, 64).unwrap();
        assert_eq!(again.memory.track_count(), 1);
        assert_eq!(again.memory.sample_rate(), R);

        // A folder that exists without a session is fine: only a memory.json blocks.
        let empty = scratch("exists-empty");
        std::fs::create_dir_all(&empty).unwrap();
        assert!(create(&empty, R, 64).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&empty);
    }

    #[test]
    fn save_replaces_memory_json_whole_and_leaves_no_temporary_file() {
        let dir = scratch("atomic-save");
        let mut session = create(&dir, R, 64).unwrap();
        let listing = |dir: &Path| {
            let mut names: Vec<String> = std::fs::read_dir(dir)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        };
        let created = std::fs::read_to_string(dir.join("memory.json")).unwrap();
        assert!(
            Memory::from_json(&created).is_ok(),
            "create wrote a whole file"
        );
        assert!(
            !listing(&dir).iter().any(|n| n.ends_with(".tmp")),
            "{:?}",
            listing(&dir)
        );

        track::add(&mut session, "vox", TrackKind::Audio).unwrap();
        track::add(&mut session, "keys", TrackKind::Midi).unwrap();
        save(&mut session).unwrap();
        let saved = std::fs::read_to_string(dir.join("memory.json")).unwrap();
        assert_ne!(saved, created, "the existing file was updated");
        assert_eq!(Memory::from_json(&saved).unwrap().track_count(), 2);

        // Saving again changes nothing and leaves only the session's own files.
        save(&mut session).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("memory.json")).unwrap(),
            saved
        );
        for folder in [dir.clone(), dir.join("plugins"), dir.join("audio")] {
            let listing = listing(&folder);
            assert!(
                !listing.iter().any(|n| n.ends_with(".tmp")),
                "{}: {listing:?}",
                folder.display()
            );
        }
        assert_eq!(
            listing(&dir),
            ["audio", "bounces", "memory.json", "plugins", "stems"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_session_folder_holds_the_memory_and_the_audio() {
        let dir = scratch("saved");
        let mut session = create(&dir, R, 128).unwrap();
        assert_eq!(
            session.memory.name(),
            dir.file_name().unwrap().to_str().unwrap()
        );
        assert!(
            dir.join("memory.json").is_file(),
            "a session is a folder from the start"
        );
        assert!(dir.join("audio").is_dir());
        assert!(session.history.is_clean());
        let t = track::add(&mut session, "t", TrackKind::Audio).unwrap();
        let mut tone = PlanarBuffer::new(2, 256);
        tone.fill(0.5);
        session.audio.insert("audio/tone.wav", tone);
        let clip = clip::add(&mut session, t, "audio/tone.wav", TimePosition::ZERO).unwrap();
        crate::marker::add(&mut session, "m", TimePosition::from_samples(7)).unwrap();
        assert!(!session.history.is_clean());
        assert_eq!(session.folder, dir);

        save(&mut session).unwrap();
        assert!(session.history.is_clean());
        assert!(
            dir.join("audio/tone.wav").is_file(),
            "the clip's audio was written"
        );
        track::add(&mut session, "later", TrackKind::Audio).unwrap();
        assert!(!session.history.is_clean());

        let mut reopened = open(&dir, 128).unwrap();
        assert_eq!(reopened.memory.name(), session.memory.name());
        assert!(reopened.memory.track(t).is_ok());
        assert_eq!(reopened.memory.markers().len(), 1);
        assert!(reopened.history.is_clean());
        assert_eq!(reopened.folder, dir);
        assert_eq!(reopened.engine.sample_rate(), R);
        assert_eq!(reopened.engine.max_frames(), 128);
        let audio = reopened
            .audio
            .get("audio/tone.wav".as_ref())
            .expect("audio loaded");
        assert_eq!(audio.frames(), 256);
        assert_eq!(audio.channel(0)[10], 0.5);
        crate::transport::start(&mut reopened).unwrap();
        assert!(steps::render_blocks(&mut reopened, 2).unwrap().peak() > 0.3);

        // A second save writes nothing twice and keeps the file.
        save(&mut reopened).unwrap();
        assert!(dir.join("audio/tone.wav").is_file());

        // A missing file opens fine; its clip is silent.
        std::fs::remove_file(dir.join("audio/tone.wav")).unwrap();
        let mut silent = open(&dir, 128).unwrap();
        assert!(silent.audio.get("audio/tone.wav".as_ref()).is_none());
        assert!(matches!(
            warnings(&mut silent).as_slice(),
            [Warning::MissingAudio { key, error: SuperbError::Io { .. } }]
                if key == Path::new("audio/tone.wav")
        ));
        assert!(silent.memory.clip(clip).is_ok());
        crate::transport::start(&mut silent).unwrap();
        assert!(steps::render_blocks(&mut silent, 2).unwrap().is_silent());

        assert!(open(dir.join("missing"), 128).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tempo_and_meter_changes_are_edits_that_reach_the_engine() {
        let mut session = create(scratch("tempo_meter"), R, 64).unwrap();
        let steps = session.history.undo_len();
        tempo_change(
            &mut session,
            BeatPosition::new(4.0),
            Some(TempoChange::Step(240.0)),
        )
        .unwrap();
        meter_change(&mut session, 2, Some(TimeSignature::new(3, 4).unwrap())).unwrap();
        assert_eq!(session.history.undo_len(), steps + 2);
        assert_eq!(
            session.memory.tempo_map().tempo_at(BeatPosition::new(5.0)),
            240.0
        );
        assert_eq!(
            session.memory.tempo_map().meter_at(BeatPosition::new(4.0)),
            TimeSignature::new(3, 4).unwrap()
        );
        assert!(
            meter_change(&mut session, 1, None).is_err(),
            "bar 1 keeps a meter"
        );
        assert!(tempo_change(&mut session, BeatPosition::new(9.0), None).is_err());

        // The engine gets the map at the next rebuild.
        crate::transport::start(&mut session).unwrap();
        steps::render_blocks(&mut session, 1).unwrap();
        let engine_map = session
            .audio_thread
            .as_ref()
            .unwrap()
            .engine()
            .transport()
            .tempo_map();
        assert_eq!(engine_map.tempo_at(BeatPosition::new(5.0)), 240.0);
        assert_eq!(engine_map.meter_points().len(), 2);

        // Undo takes both back, redo returns them, and removing works.
        assert!(undo(&mut session).unwrap());
        assert!(undo(&mut session).unwrap());
        assert_eq!(session.memory.tempo_map().tempo_points().len(), 1);
        assert_eq!(session.memory.tempo_map().meter_points().len(), 1);
        assert!(redo(&mut session).unwrap());
        assert!(redo(&mut session).unwrap());
        tempo_change(&mut session, BeatPosition::new(4.0), None).unwrap();
        meter_change(&mut session, 2, None).unwrap();
        assert_eq!(session.memory.tempo_map().tempo_points().len(), 1);
        assert_eq!(session.memory.tempo_map().meter_points().len(), 1);
        assert!(undo(&mut session).unwrap());
        assert_eq!(session.memory.tempo_map().meter_points().len(), 2);
    }

    #[test]
    fn the_playhead_is_remembered_across_save_and_open() {
        let folder = scratch("playhead");
        let mut session = create(&folder, R, 64).unwrap();
        state_file(&mut session, Some(folder.join("state.json"))).unwrap();
        crate::transport::seek(&mut session, TimePosition::from_samples(4_800)).unwrap();
        steps::render_blocks(&mut session, 1).unwrap();
        save(&mut session).unwrap();
        assert_eq!(session.memory.playhead(), TimePosition::from_samples(4_800));
        let mut again = open(&folder, 64).unwrap();
        state_file(&mut again, Some(folder.join("state.json"))).unwrap();
        steps::render_blocks(&mut again, 1).unwrap();
        assert_eq!(
            crate::transport::playhead(&again),
            TimePosition::from_samples(4_800)
        );
    }

    #[test]
    fn state_is_saved_only_where_the_application_says() {
        let folder = scratch("statefile");
        let mut session = create(&folder, R, 64).unwrap();
        let vox = track::add(&mut session, "vox", TrackKind::Audio).unwrap();
        save(&mut session).unwrap();
        // Without a state file, a switch is not saved and does not make the
        // session unsaved either.
        track::mute(&mut session, vox, true).unwrap();
        assert!(session.history.is_clean(), "state is not unsaved work");
        save(&mut session).unwrap();
        let text = std::fs::read_to_string(folder.join("memory.json")).unwrap();
        assert!(
            !text.contains("\"mute\""),
            "memory.json carries no state: {text}"
        );
        let plain = open(&folder, 64).unwrap();
        assert!(!plain.memory.track(vox).unwrap().state.mute);

        // With one, every switch lands there at once, and comes back.
        let state = folder.join("state.json");
        state_file(&mut session, Some(state.clone())).unwrap();
        assert!(state.is_file());
        track::solo(&mut session, vox, true).unwrap();
        crate::transport::looping(&mut session, true).unwrap();
        crate::metronome::on(&mut session, true).unwrap();
        crate::metronome::count_in(&mut session, 1).unwrap();
        let written = std::fs::read_to_string(&state).unwrap();
        assert!(written.contains("\"solo\": true") && written.contains("\"looping\": true"));
        crate::transport::seek(&mut session, TimePosition::from_samples(960)).unwrap();
        steps::render_blocks(&mut session, 1).unwrap();
        save(&mut session).unwrap();

        let mut again = open(&folder, 64).unwrap();
        assert!(
            !again.memory.track(vox).unwrap().state.mute,
            "not until asked"
        );
        state_file(&mut again, Some(state.clone())).unwrap();
        let t = again.memory.track(vox).unwrap();
        assert!(t.state.mute && t.state.solo);
        assert!(again.memory.looping());
        assert!(again.memory.metronome().enabled);
        assert_eq!(again.memory.metronome().count_in, 1);
        assert_eq!(again.memory.playhead(), TimePosition::from_samples(960));
        steps::render_blocks(&mut again, 1).unwrap();
        assert_eq!(
            crate::transport::playhead(&again),
            TimePosition::from_samples(960)
        );
        assert!(again.history.is_clean());

        // `None` stops writing; the file stays as it was.
        state_file(&mut again, None).unwrap();
        track::mute(&mut again, vox, false).unwrap();
        assert!(std::fs::read_to_string(&state)
            .unwrap()
            .contains("\"mute\": true"));
    }

    #[test]
    fn a_file_is_imported_into_the_folder_under_a_free_name() {
        let folder = scratch("import");
        let mut session = create(&folder, R, 64).unwrap();
        let vox = track::add(&mut session, "vox", TrackKind::Audio).unwrap();
        let mut tone = PlanarBuffer::new(1, 4_800);
        tone.fill(0.25);
        let file = scratch("import-src").join("tone.wav");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        crate::primitives::io::wav::write(
            &file,
            &tone,
            R,
            crate::primitives::io::wav::WavFormat::Float32,
        )
        .unwrap();
        let steps = session.history.undo_len();
        let imported = import_audio(&mut session, &file, None).unwrap();
        let key = imported.key.clone();
        assert_eq!(key, PathBuf::from("audio/tone.wav"));
        assert_eq!(imported.source_rate, R);
        assert_eq!(imported.source_bits, Some(32));
        assert!(!imported.resampled);
        assert_eq!((imported.channels, imported.frames), (1, 4_800));
        assert!(imported.to_string().contains("32-bit"), "{imported}");
        assert!(
            folder.join(&key).is_file(),
            "copied into the session folder"
        );
        assert_eq!(session.audio.get(&key).unwrap().frames(), 4_800);
        assert_eq!(session.history.undo_len(), steps, "not an edit");
        let clip = clip::add(&mut session, vox, key.clone(), TimePosition::ZERO).unwrap();
        assert_eq!(session.history.undo_len(), steps + 1, "placing it is");
        assert_eq!(
            session.memory.clip(clip).unwrap().length(),
            TimeDuration::from_samples(4_800)
        );
        let again = import_audio(&mut session, &file, None).unwrap();
        assert_eq!(again.key, PathBuf::from("audio/tone 2.wav"), "a free name");
        assert!(import_audio(&mut session, folder.join("missing.wav"), None).is_err());

        // A file at another rate: resampled with `files`, refused without.
        let other = file.with_file_name("slow.wav");
        crate::primitives::io::wav::write(
            &other,
            &tone,
            SampleRate::CD,
            crate::primitives::io::wav::WavFormat::Float32,
        )
        .unwrap();
        let slow = import_audio(&mut session, &other, None);
        if cfg!(feature = "files") {
            let slow = slow.unwrap();
            assert!(
                slow.resampled && slow.source_rate == SampleRate::CD,
                "{slow}"
            );
            let frames = session.audio.get(&slow.key).unwrap().frames();
            assert!(
                (frames as i64 - 4_800 * 48_000 / 44_100).abs() <= 2,
                "{frames}"
            );
        } else {
            assert!(slow.is_err());
        }
    }

    #[test]
    fn a_cancelled_import_writes_nothing_and_progress_counts_its_steps() {
        let folder = scratch("import-cancel");
        let mut session = create(&folder, R, 64).unwrap();
        let mut tone = PlanarBuffer::new(1, 480);
        tone.fill(0.25);
        let file = scratch("import-cancel-src").join("tone.wav");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        crate::primitives::io::wav::write(
            &file,
            &tone,
            R,
            crate::primitives::io::wav::WavFormat::Float32,
        )
        .unwrap();
        let cancelled = Progress::new();
        cancelled.cancel();
        assert_eq!(
            import_audio(&mut session, &file, Some(&cancelled)),
            Err(SuperbError::Cancelled)
        );
        let audio = folder.join("audio");
        assert!(
            !audio.exists() || std::fs::read_dir(&audio).unwrap().next().is_none(),
            "nothing written"
        );
        assert_eq!(session.audio.len(), 0);

        let progress = Progress::new();
        let imported = import_audio(&mut session, &file, Some(&progress)).unwrap();
        assert_eq!((progress.done(), progress.total()), (2, 2));
        let names: Vec<_> = std::fs::read_dir(&audio)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, [imported.key.file_name().unwrap()], "no temporary");
        let _ = std::fs::remove_dir_all(&folder);
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    /// Which of the per-scope revisions differ between two readings.
    fn moved(before: Revisions, after: Revisions) -> Vec<&'static str> {
        [
            ("session", before.session, after.session),
            ("tracks", before.tracks, after.tracks),
            ("clips", before.clips, after.clips),
            ("markers", before.markers, after.markers),
            ("timeline", before.timeline, after.timeline),
            ("state", before.state, after.state),
        ]
        .into_iter()
        .filter(|(_, a, b)| a != b)
        .map(|(name, _, _)| name)
        .collect()
    }

    #[test]
    fn each_revision_moves_for_its_own_edits_only() {
        let folder = scratch("revisions");
        let mut session = create(&folder, R, 64).unwrap();
        let mut last = (session.memory.revision(), session.memory.revisions());
        let mut check = |session: &Session, expect: &[&str], what: &str| {
            let now = (session.memory.revision(), session.memory.revisions());
            assert!(now.0 > last.0, "{what}: the whole revision moves too");
            assert_eq!(moved(last.1, now.1), expect, "{what}");
            last = now;
        };
        let vox = track::add(&mut session, "vox", TrackKind::Audio).unwrap();
        check(&session, &["tracks"], "track::add");
        let mut tone = PlanarBuffer::new(2, 480);
        tone.fill(0.5);
        session.audio.insert("tone.wav", tone);
        clip::add(&mut session, vox, "tone.wav", TimePosition::ZERO).unwrap();
        check(&session, &["clips"], "clip::add");
        crate::marker::add(&mut session, "verse", TimePosition::from_samples(100)).unwrap();
        check(&session, &["markers"], "marker::add");
        tempo(&mut session, 100.0).unwrap();
        check(&session, &["timeline"], "session::tempo");
        track::mute(&mut session, vox, true).unwrap();
        check(&session, &["tracks", "state"], "track::mute");
        assert!(undo(&mut session).unwrap());
        check(&session, &["timeline"], "undo of the tempo");
        assert!(undo(&mut session).unwrap());
        check(&session, &["markers"], "undo of the marker");
        assert!(redo(&mut session).unwrap());
        check(&session, &["markers"], "redo of the marker");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn state_with_no_state_file_is_a_warning_once() {
        let folder = scratch("state-warning");
        let mut session = create(&folder, R, 64).unwrap();
        let vox = track::add(&mut session, "vox", TrackKind::Audio).unwrap();
        assert!(warnings(&mut session).is_empty());
        track::mute(&mut session, vox, true).unwrap();
        track::mute(&mut session, vox, false).unwrap();
        assert_eq!(warnings(&mut session), [Warning::StateNotSaved]);
        assert!(warnings(&mut session).is_empty(), "handed over once");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_saved_playhead_survives_a_state_change_before_any_block() {
        let folder = scratch("playhead");
        let mut session = create(&folder, R, 64).unwrap();
        let vox = track::add(&mut session, "vox", TrackKind::Audio).unwrap();
        let state = layout(&session).state();
        state_file(&mut session, Some(state.clone())).unwrap();
        crate::transport::seek(&mut session, TimePosition::from_samples(6_400)).unwrap();
        save(&mut session).unwrap();
        drop(session);

        let mut session = open(&folder, 64).unwrap();
        state_file(&mut session, Some(state.clone())).unwrap();
        // No block has run, so the engine has not applied the seek yet.
        track::mute(&mut session, vox, true).unwrap();
        assert_eq!(session.memory.playhead(), TimePosition::from_samples(6_400));
        assert_eq!(
            Memory::load_state(&state).unwrap().playhead,
            6_400,
            "the state file keeps it too"
        );
    }

    #[test]
    fn a_tempo_ramp_is_two_changes_and_undoes() {
        let mut session = create(scratch("ramp"), R, 64).unwrap();
        // From 120 at the start, gliding to 60 at beat 4, held from there.
        tempo_change(
            &mut session,
            BeatPosition::ZERO,
            Some(TempoChange::Ramp(120.0)),
        )
        .unwrap();
        tempo_change(
            &mut session,
            BeatPosition::new(4.0),
            Some(TempoChange::Step(60.0)),
        )
        .unwrap();
        let map = session.memory.tempo_map();
        assert_eq!(map.tempo_at(BeatPosition::new(2.0)), 90.0, "half way");
        assert_eq!(map.tempo_at(BeatPosition::new(6.0)), 60.0, "held after");
        let seconds = map.beat_to_seconds(BeatPosition::new(4.0));
        assert!(seconds > 2.0 && seconds < 4.0, "between all-120 and all-60");

        // Moving the starting tempo leaves the start a ramp.
        tempo(&mut session, 100.0).unwrap();
        let start = session.memory.tempo_map().tempo_points()[0];
        assert!(start.ramp && start.bpm == 100.0);

        // A step at the same beat turns the ramp off; undo turns it back on.
        session.history.seal();
        tempo_change(
            &mut session,
            BeatPosition::ZERO,
            Some(TempoChange::Step(100.0)),
        )
        .unwrap();
        assert!(!session.memory.tempo_map().tempo_points()[0].ramp);
        assert!(undo(&mut session).unwrap());
        assert!(session.memory.tempo_map().tempo_points()[0].ramp);

        // The start cannot be removed; the arrival can, and then nothing glides.
        assert!(tempo_change(&mut session, BeatPosition::ZERO, None).is_err());
        tempo_change(&mut session, BeatPosition::new(4.0), None).unwrap();
        assert_eq!(
            session.memory.tempo_map().tempo_at(BeatPosition::new(2.0)),
            100.0
        );
    }

    /// Where each click starts: the first sounding sample after silence.
    fn click_onsets(audio: &PlanarBuffer) -> Vec<i64> {
        let samples = audio.channel(0);
        let mut onsets = Vec::new();
        let mut quiet = 3_000; // longer than a click
        for (i, s) in samples.iter().enumerate() {
            if *s == 0.0 {
                quiet += 1;
            } else {
                if quiet >= 3_000 {
                    onsets.push(i as i64 - 1); // a click opens on a zero sample
                }
                quiet = 0;
            }
        }
        onsets
    }

    #[test]
    fn the_click_follows_a_tempo_ramp_beat_for_beat() {
        // Large blocks and a steep ramp: the tempo moves inside every block.
        let mut session = create(scratch("ramp-click"), R, 1_024).unwrap();
        tempo_change(
            &mut session,
            BeatPosition::ZERO,
            Some(TempoChange::Ramp(60.0)),
        )
        .unwrap();
        tempo_change(
            &mut session,
            BeatPosition::new(64.0),
            Some(TempoChange::Step(240.0)),
        )
        .unwrap();
        crate::metronome::on(&mut session, true).unwrap();
        crate::transport::start(&mut session).unwrap();
        let blocks = 1_400; // about half a minute
        let audio = steps::render_blocks(&mut session, blocks).unwrap();

        let map = session.memory.tempo_map();
        let end = (blocks * 1_024) as i64;
        let expected: Vec<i64> = (0..)
            .map(|beat| {
                map.beat_to_samples(BeatPosition::new(beat as f64))
                    .samples()
            })
            .take_while(|at| *at < end - 1)
            .collect();
        let heard = click_onsets(&audio);
        assert!(expected.len() > 60, "{} beats", expected.len());
        assert_eq!(
            heard.len(),
            expected.len(),
            "a click per beat, no more, no fewer"
        );
        for (heard, expected) in heard.iter().zip(&expected) {
            assert!(
                (heard - expected).abs() <= 1,
                "click at {heard}, beat at {expected}"
            );
        }
    }
}
