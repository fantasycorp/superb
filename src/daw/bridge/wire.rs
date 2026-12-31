//! The wire format: what a screen receives (a [`Snapshot`], then [`Event`]s)
//! and sends ([`Command`]s), as JSON. Ids are plain numbers (raw ids are
//! small counters, well inside a JavaScript number's exact range). The
//! TypeScript twins live in `packages/react/generated`, written from these
//! types by ts-rs; a test fails when they drift.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Everything a screen shows, at one revision.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// Moves whenever anything below changes.
    pub revision: u64,
    /// The transport.
    pub transport: TransportState,
    /// The tracks that are not archived, top to bottom.
    pub tracks: Vec<TrackState>,
    /// Their clips, in track order.
    pub clips: Vec<ClipState>,
    /// Each track's devices: its instrument, then its inserts.
    pub devices: Vec<TrackDevices>,
}

/// The transport, as [`crate::daw::state::Transport`] reads it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TransportState {
    /// Playing.
    pub playing: bool,
    /// Recording.
    pub recording: bool,
    /// Looping.
    pub looping: bool,
    /// The click is on.
    pub click: bool,
    /// Beats per minute at the start.
    pub tempo: f64,
    /// The meter at the start: beats in a bar, and the beat's note value.
    pub meter: [u32; 2],
    /// The playhead in beats, when the snapshot was taken (the high-rate
    /// frame carries it between snapshots).
    pub beats: f64,
    /// The playhead as bars.beats.16ths, `"2.1.1"`.
    pub position: String,
}

/// What a track holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum TrackKind {
    /// Audio clips.
    Audio,
    /// MIDI clips.
    Midi,
    /// A submix bus.
    Bus,
}

/// One track.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TrackState {
    /// Its raw id.
    pub id: u64,
    /// Its name.
    pub name: String,
    /// What it holds.
    pub kind: TrackKind,
    /// Its index among all tracks, archived ones included.
    pub index: u32,
    /// Its colour as `0xRRGGBB`, if set.
    pub colour: Option<u32>,
    /// Muted.
    pub mute: bool,
    /// Soloed.
    pub solo: bool,
    /// Armed.
    pub arm: bool,
    /// The fader, in dB.
    pub volume_db: f32,
    /// Pan in `-1..=1`.
    pub pan: f32,
}

/// A MIDI note in a clip, beats relative to the clip's start.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct NoteState {
    /// Its start.
    pub beat: f64,
    /// Its length.
    pub length: f64,
    /// MIDI note number.
    pub pitch: u8,
    /// Velocity.
    pub velocity: u8,
}

/// One clip, placed in beats.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ClipState {
    /// Its raw id.
    pub id: u64,
    /// Its track's raw id.
    pub track: u64,
    /// Its name.
    pub name: String,
    /// Muted.
    pub mute: bool,
    /// Its first beat.
    pub start: f64,
    /// The beat it ends on.
    pub end: f64,
    /// A MIDI clip's notes; empty for audio.
    pub notes: Vec<NoteState>,
}

/// What a control changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Param {
    /// Parameter `param` of a track's instrument.
    Instrument {
        /// The track's raw id.
        track: u64,
        /// The parameter's number.
        param: u32,
    },
    /// A built-in effect's parameter.
    Insert {
        /// The insert's raw id.
        insert: u64,
        /// The parameter's id (`EffectParam::id`).
        param: u32,
    },
    /// A plugin's parameter.
    Plugin {
        /// The insert's raw id.
        insert: u64,
        /// The plugin's own parameter id.
        param: u32,
    },
}

/// One control of a device.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ControlState {
    /// What it changes.
    pub param: Param,
    /// Its name.
    pub label: String,
    /// Lowest value.
    pub min: f32,
    /// Highest value.
    pub max: f32,
    /// The value now, in its unit.
    pub value: f32,
    /// The unit (`"dB"`, `"ms"`, `"Hz"`, `""`).
    pub unit: String,
    /// The knob's curve is logarithmic.
    pub log: bool,
    /// The value as text (`"-18.0 dB"`).
    pub display: String,
}

/// One device in a track's chain.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DeviceState {
    /// The insert's raw id; `None` for the instrument.
    pub insert: Option<u64>,
    /// It is a plugin.
    pub plugin: bool,
    /// Its name.
    pub name: String,
    /// Not bypassed.
    pub on: bool,
    /// A line about it, if any.
    pub detail: Option<String>,
    /// Its controls.
    pub controls: Vec<ControlState>,
}

/// A track's chain.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TrackDevices {
    /// The track's raw id.
    pub track: u64,
    /// Its devices, left to right.
    pub devices: Vec<DeviceState>,
}

/// One part of the session that changed, sent whole.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Change {
    /// The transport.
    Transport {
        /// Its new state.
        transport: TransportState,
    },
    /// The track list (a track added, removed, renamed, muted, ...).
    Tracks {
        /// Every track, top to bottom.
        tracks: Vec<TrackState>,
    },
    /// The clips.
    Clips {
        /// Every clip.
        clips: Vec<ClipState>,
    },
    /// One track's chain; empty when the track went away.
    Devices {
        /// The track's raw id.
        track: u64,
        /// Its devices.
        devices: Vec<DeviceState>,
    },
}

/// What the bridge sends.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Event {
    /// Everything: the first event, and the answer to [`Command::Resync`].
    Snapshot {
        /// The state.
        snapshot: Snapshot,
    },
    /// What changed since the last event.
    Changed {
        /// The revision these changes bring the screen to.
        revision: u64,
        /// The parts that changed.
        changes: Vec<Change>,
    },
}

/// The phase of a continuous edit (a knob or fader drag): one undo step
/// from `begin` to `end`, however many `perform`s come between.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "phase", rename_all = "camelCase")]
pub enum Gesture {
    /// The pointer took hold: a new undo step starts.
    Begin,
    /// A value, in the control's unit.
    Perform {
        /// The value.
        value: f64,
    },
    /// The pointer let go: the undo step ends.
    End,
}

/// What a screen asks for.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Command {
    /// Start playing.
    Play,
    /// Stop, keeping the place.
    Pause,
    /// Stop (a second stop rewinds).
    Stop,
    /// Record on the armed tracks (needs feature `devices`).
    Record,
    /// Play or stop.
    Toggle,
    /// Loop on or off.
    Loop {
        /// On.
        on: bool,
    },
    /// The click on or off.
    Click {
        /// On.
        on: bool,
    },
    /// The tempo, as a gesture (`perform` carries beats per minute).
    Tempo {
        /// The phase.
        gesture: Gesture,
    },
    /// Move the playhead to a beat.
    Seek {
        /// The beat.
        beat: f64,
    },
    /// Mute a track.
    Mute {
        /// The track's raw id.
        track: u64,
        /// On.
        on: bool,
    },
    /// Solo a track.
    Solo {
        /// The track's raw id.
        track: u64,
        /// On.
        on: bool,
    },
    /// Arm a track.
    Arm {
        /// The track's raw id.
        track: u64,
        /// On.
        on: bool,
    },
    /// A track's fader, as a gesture (`perform` carries dB).
    Volume {
        /// The track's raw id.
        track: u64,
        /// The phase.
        gesture: Gesture,
    },
    /// A track's pan, as a gesture (`perform` carries `-1..=1`).
    Pan {
        /// The track's raw id.
        track: u64,
        /// The phase.
        gesture: Gesture,
    },
    /// A device parameter, as a gesture (`perform` carries the value in the
    /// control's unit).
    Param {
        /// Which parameter.
        param: Param,
        /// The phase.
        gesture: Gesture,
    },
    /// An insert on or off.
    Device {
        /// The insert's raw id.
        insert: u64,
        /// On.
        on: bool,
    },
    /// Move a clip to a track and beat: one undo step.
    MoveClip {
        /// The clip's raw id.
        clip: u64,
        /// The track's raw id.
        track: u64,
        /// The beat.
        beat: f64,
    },
    /// Undo the last step.
    Undo,
    /// Redo.
    Redo,
    /// Send a whole [`Snapshot`] next.
    Resync,
}
