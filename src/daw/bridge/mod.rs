//! A React screen over a [`Session`]: snapshots with revisions, change
//! events, typed commands with begin/perform/end gestures, and a binary
//! high-rate frame for meters and the playhead. Feature `bridge`, off by
//! default; with it off none of this is compiled and the SDK is unchanged.
//! With it on nothing happens until an application opts a session in with
//! [`attach`].
//!
//! ```
//! use superb::daw::bridge::{self, Command, Event, Gesture};
//! use superb::daw::*;
//!
//! let mut set = session::new()?;
//! let bass = track::add(&mut set, "Bass", TrackKind::Midi)?;
//! track::instrument(&mut set, bass, Instrument::Subtractive)?;
//! clip::add(&mut set, bass, sequence::notes("C2 . C2 Eb2 . G2 . Bb1", 0.5)?, TimePosition::ZERO)?;
//!
//! let mut link = bridge::attach(&mut set);
//! // The first event is the whole state; send it to the screen as JSON.
//! let Some(Event::Snapshot { snapshot }) = link.events(&mut set)? else { unreachable!() };
//! assert_eq!(snapshot.tracks[0].name, "Bass");
//! let json = bridge::encode(&Event::Snapshot { snapshot });
//! assert!(json.starts_with(b"{\"type\":\"snapshot\""));
//!
//! // A fader drag from the screen: one undo step.
//! let id = bass.raw();
//! for gesture in [Gesture::Begin, Gesture::Perform { value: -6.0 }, Gesture::End] {
//!     link.apply(&mut set, Command::Volume { track: id, gesture })?;
//! }
//! let mute = format!(r#"{{"type":"mute","track":{id},"on":true}}"#);
//! link.apply(&mut set, bridge::decode(mute.as_bytes())?)?;
//! let Some(Event::Changed { changes, .. }) = link.events(&mut set)? else { unreachable!() };
//! assert_eq!(changes.len(), 1); // the track list, with the new fader and mute
//!
//! // Sixty times a second: the playhead and every meter, 16 + 16 bytes a track.
//! assert_eq!(link.frame(&set).len(), 32);
//! # let _ = std::fs::remove_dir_all(&set.folder);
//! # Ok::<(), SuperbError>(())
//! ```
//!
//! **Why `attach(&mut Session) -> Bridge` and not an `Arc<Mutex<Session>>`.**
//! The SDK's rule is that the application owns its `Session` and every edit
//! takes `&mut Session`; a bridge that kept a shared handle would force a
//! lock on every SDK user and a second owner on every plugin. So the
//! [`Bridge`] holds no reference: it is a plain value (`Send`) beside the
//! session, and each call takes the session it serves. `attach` takes
//! `&mut` because opting in edits the session (it seals the undo history,
//! so the screen's first gesture starts its own step) and so the borrow
//! checker proves nothing else is mid-edit. One bridge per session, as many
//! sessions (plugin instances) as you like, no globals.
//!
//! **Threads.** The audio thread does nothing new: meters and the playhead
//! are atomics it already writes, and [`Bridge::frame`] reads them with
//! relaxed loads and swaps, so it never blocks the audio thread and never
//! waits on it. [`Bridge::frame`] reads (and resets) each strip's peak
//! hold, so use it instead of [`crate::daw::state::Meter`] on a bridged
//! session, not beside it.
//!
//! **Frame layout** (little-endian): byte 0 [`FRAME_VERSION`], byte 1 flags
//! (bit 0 playing, bit 1 recording), bytes 2..4 the track count `n` as
//! `u16`, bytes 4..8 zero, bytes 8..16 the playhead in beats as `f64`; then
//! per track 16 bytes: its raw id as `u64`, the left and right peak since
//! the last frame as `f32` (linear, 1.0 = full scale). [`Frame::decode`]
//! reads it back; `packages/react/src/frame.ts` is the TypeScript reader.

mod wire;

pub use wire::{
    Change, ClipState, Command, ControlState, DeviceState, Event, Gesture, NoteState, Param,
    Snapshot, TrackDevices, TrackKind, TrackState, TransportState,
};

use crate::audio::transport::TransportState as Play;
use crate::audio::{Result, SuperbError};
use crate::daw::primitives::plugins::PluginParamId;
use crate::daw::primitives::session::{EffectParam, TrackKind as Kind};
use crate::daw::primitives::{ClipId, InsertId, TrackId};
use crate::daw::session::Session;
use crate::daw::state::{self, DeviceKind, Target, Transport};
use crate::daw::{insert, plugins, session, track};

/// The frame layout's version, its first byte.
pub const FRAME_VERSION: u8 = 1;
/// Bytes before the first track in a frame.
pub const FRAME_HEADER: usize = 16;
/// Bytes per track in a frame.
pub const FRAME_TRACK: usize = 16;

/// One session's link to a screen. Made by [`attach`]; holds no reference
/// to the session, so every call takes it.
#[derive(Debug, Default)]
pub struct Bridge {
    revision: u64,
    last: Option<Snapshot>,
    memory_revision: Option<u64>,
    frame: Vec<u8>,
}

/// Opts `session` in: returns its bridge, whose first [`Bridge::events`] is
/// a whole [`Snapshot`]. Seals the undo history so the screen's first
/// gesture is its own step. Drop the bridge to detach; nothing else changes.
///
/// Made of: `UndoStack::seal`.
pub fn attach(session: &mut Session) -> Bridge {
    session.history.seal();
    Bridge::default()
}

/// An event as the JSON a screen parses.
pub fn encode(event: &Event) -> Vec<u8> {
    serde_json::to_vec(event).unwrap_or_default()
}

/// A command from the JSON a screen sends.
pub fn decode(bytes: &[u8]) -> Result<Command> {
    serde_json::from_slice(bytes).map_err(|_| SuperbError::InvalidArgument {
        what: "bridge command",
    })
}

impl Bridge {
    /// The revision the screen was last sent.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The whole state now, at a new revision when anything changed. The
    /// base the next [`events`](Bridge::events) are counted from.
    pub fn snapshot(&mut self, session: &mut Session) -> Result<Snapshot> {
        let transport = transport_state(session);
        let tracks = tracks(session);
        let clips = clips(session);
        let devices = devices(session)?;
        let changed = self.last.as_ref().is_none_or(|l| {
            l.transport != transport
                || l.tracks != tracks
                || l.clips != clips
                || l.devices != devices
        });
        if changed {
            self.revision += 1;
        }
        let snapshot = Snapshot {
            revision: self.revision,
            transport,
            tracks,
            clips,
            devices,
        };
        self.last = Some(snapshot.clone());
        self.memory_revision = Some(session.memory.revision());
        Ok(snapshot)
    }

    /// What changed since the last event: a [`Event::Snapshot`] first and
    /// after [`Command::Resync`], then [`Event::Changed`], or `None` when
    /// nothing did. The playhead moving while playing is not a change (the
    /// [`frame`](Bridge::frame) carries it). Call it on the UI's timer.
    pub fn events(&mut self, session: &mut Session) -> Result<Option<Event>> {
        let Some(last) = self.last.take() else {
            let snapshot = self.snapshot(session)?;
            return Ok(Some(Event::Snapshot { snapshot }));
        };
        let mut next = last.clone();
        let mut changes = Vec::new();

        let transport = transport_state(session);
        let moved = if transport.playing && last.transport.playing {
            TransportState {
                beats: last.transport.beats,
                position: last.transport.position.clone(),
                ..transport.clone()
            } != last.transport
        } else {
            transport != last.transport
        };
        if moved {
            next.transport = transport.clone();
            changes.push(Change::Transport { transport });
        }

        if self.memory_revision != Some(session.memory.revision()) {
            self.memory_revision = Some(session.memory.revision());
            let tracks = tracks(session);
            if tracks != last.tracks {
                changes.push(Change::Tracks {
                    tracks: tracks.clone(),
                });
                next.tracks = tracks;
            }
            let clips = clips(session);
            if clips != last.clips {
                changes.push(Change::Clips {
                    clips: clips.clone(),
                });
                next.clips = clips;
            }
            let devices = devices(session)?;
            for chain in &devices {
                if !last.devices.contains(chain) {
                    changes.push(Change::Devices {
                        track: chain.track,
                        devices: chain.devices.clone(),
                    });
                }
            }
            for gone in last
                .devices
                .iter()
                .filter(|old| devices.iter().all(|d| d.track != old.track))
            {
                changes.push(Change::Devices {
                    track: gone.track,
                    devices: Vec::new(),
                });
            }
            next.devices = devices;
        }

        if changes.is_empty() {
            self.last = Some(last);
            return Ok(None);
        }
        self.revision += 1;
        next.revision = self.revision;
        self.last = Some(next);
        Ok(Some(Event::Changed {
            revision: self.revision,
            changes,
        }))
    }

    /// Does what the screen asked. A gesture's `begin` and `end` seal the
    /// undo history, so everything between is one step.
    ///
    /// Made of: `state::Transport`, `state::seek`, `state::move_clip`,
    /// `track::{mute, solo, arm, volume, pan, instrument_param}`,
    /// `insert::{param, bypass}`, `plugins::param`, `session::{undo, redo}`.
    pub fn apply(&mut self, session: &mut Session, command: Command) -> Result<()> {
        let id = TrackId::from_raw;
        match command {
            Command::Play => Transport::play(session),
            Command::Pause => Transport::pause(session),
            Command::Stop => Transport::stop(session),
            Command::Record => record(session),
            Command::Toggle => Transport::toggle(session),
            Command::Loop { on } => Transport::set_loop(session, on),
            Command::Click { on } => Transport::set_click(session, on),
            Command::Tempo { gesture } => gesture_do(session, gesture, Transport::set_tempo),
            Command::Seek { beat } => state::seek(session, beat),
            Command::Mute { track: t, on } => track::mute(session, id(t), on),
            Command::Solo { track: t, on } => track::solo(session, id(t), on),
            Command::Arm { track: t, on } => track::arm(session, id(t), on),
            Command::Volume { track: t, gesture } => {
                gesture_do(session, gesture, |s, v| track::volume(s, id(t), v as f32))
            }
            Command::Pan { track: t, gesture } => {
                gesture_do(session, gesture, |s, v| track::pan(s, id(t), v as f32))
            }
            Command::Param { param, gesture } => {
                let target = target(param)?;
                gesture_do(session, gesture, |s, v| set(s, target, v))
            }
            Command::Device { insert: i, on } => {
                insert::bypass(session, InsertId::from_raw(i), !on)
            }
            Command::MoveClip {
                clip,
                track: t,
                beat,
            } => state::move_clip(session, ClipId::from_raw(clip), id(t), beat),
            Command::Undo => session::undo(session).map(|_| ()),
            Command::Redo => session::redo(session).map(|_| ()),
            Command::Resync => {
                self.last = None;
                Ok(())
            }
        }
    }

    /// The high-rate frame now (layout in the [module docs](self)): the
    /// playhead and each track's peak since the last frame. Reuses one
    /// buffer, so it allocates only when the track count grows.
    pub fn frame(&mut self, session: &Session) -> &[u8] {
        let buf = &mut self.frame;
        buf.clear();
        let t = crate::daw::transport::state(session);
        let flags = u8::from(t != Play::Stopped) | (u8::from(t == Play::Recording) << 1);
        let live = || session.memory.tracks().iter().filter(|t| !t.state.archived);
        let n = live().count().min(usize::from(u16::MAX));
        buf.push(FRAME_VERSION);
        buf.push(flags);
        buf.extend_from_slice(&(n as u16).to_le_bytes());
        buf.extend_from_slice(&[0; 4]);
        buf.extend_from_slice(&state::playhead(session).to_le_bytes());
        for t in live().take(n) {
            let (l, r) = session
                .mixer
                .strip(t.id())
                .map_or((0.0, 0.0), |s| (s.take_peak(0), s.take_peak(1)));
            buf.extend_from_slice(&t.id().raw().to_le_bytes());
            buf.extend_from_slice(&l.to_le_bytes());
            buf.extend_from_slice(&r.to_le_bytes());
        }
        &self.frame
    }
}

/// A high-rate frame, read back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    /// Playing.
    pub playing: bool,
    /// Recording.
    pub recording: bool,
    /// The playhead in beats.
    pub beats: f64,
    /// Each track's raw id and its left and right peak.
    pub meters: Vec<(u64, f32, f32)>,
}

impl Frame {
    /// Reads a frame; `None` when it is short or another version.
    pub fn decode(bytes: &[u8]) -> Option<Frame> {
        let head = bytes.get(..FRAME_HEADER)?;
        if head[0] != FRAME_VERSION {
            return None;
        }
        let n = usize::from(u16::from_le_bytes([head[2], head[3]]));
        let body = bytes.get(FRAME_HEADER..FRAME_HEADER + n * FRAME_TRACK)?;
        let f32_at =
            |b: &[u8], at: usize| f32::from_le_bytes(b[at..at + 4].try_into().unwrap_or([0; 4]));
        Some(Frame {
            playing: head[1] & 1 != 0,
            recording: head[1] & 2 != 0,
            beats: f64::from_le_bytes(head[8..16].try_into().ok()?),
            meters: body
                .as_chunks::<FRAME_TRACK>()
                .0
                .iter()
                .map(|c| {
                    let id = u64::from_le_bytes(c[..8].try_into().unwrap_or([0; 8]));
                    (id, f32_at(c, 8), f32_at(c, 12))
                })
                .collect(),
        })
    }
}

#[cfg(feature = "devices")]
fn record(session: &mut Session) -> Result<()> {
    Transport::record(session)
}

#[cfg(not(feature = "devices"))]
fn record(_: &mut Session) -> Result<()> {
    Err(SuperbError::InvalidState {
        why: "recording needs the devices feature",
    })
}

fn gesture_do(
    session: &mut Session,
    gesture: Gesture,
    perform: impl FnOnce(&mut Session, f64) -> Result<()>,
) -> Result<()> {
    match gesture {
        Gesture::Begin | Gesture::End => {
            session.history.seal();
            Ok(())
        }
        Gesture::Perform { value } => perform(session, value),
    }
}

fn target(param: Param) -> Result<Target> {
    Ok(match param {
        Param::Instrument { track, param } => Target::Instrument {
            track: TrackId::from_raw(track),
            param,
        },
        Param::Insert { insert, param } => Target::Insert {
            insert: InsertId::from_raw(insert),
            param: EffectParam::from_id(param).ok_or(SuperbError::InvalidArgument {
                what: "effect parameter",
            })?,
        },
        Param::Plugin { insert, param } => Target::Plugin {
            insert: InsertId::from_raw(insert),
            param: PluginParamId::new(param),
        },
    })
}

fn set(session: &mut Session, target: Target, value: f64) -> Result<()> {
    match target {
        Target::Instrument { track: t, param } => {
            track::instrument_param(session, t, param, value as f32)
        }
        Target::Insert { insert: i, param } => insert::param(session, i, param, value as f32),
        Target::Plugin { insert: i, param } => plugins::param(session, i, param, value),
    }
}

fn param_of(target: Target) -> Param {
    match target {
        Target::Instrument { track, param } => Param::Instrument {
            track: track.raw(),
            param,
        },
        Target::Insert { insert, param } => Param::Insert {
            insert: insert.raw(),
            param: param.id(),
        },
        Target::Plugin { insert, param } => Param::Plugin {
            insert: insert.raw(),
            param: param.raw(),
        },
    }
}

fn transport_state(session: &Session) -> TransportState {
    let t = Transport::read(session);
    TransportState {
        playing: t.playing,
        recording: t.recording,
        looping: t.looping,
        click: t.click,
        tempo: t.tempo,
        meter: [t.meter.0, t.meter.1],
        beats: t.beats,
        position: t.position.to_string(),
    }
}

fn tracks(session: &Session) -> Vec<TrackState> {
    state::rows(session)
        .into_iter()
        .map(|r| {
            let (volume_db, pan) = session
                .memory
                .track(r.track)
                .map_or((0.0, 0.0), |t| (t.state.volume_db, t.state.pan));
            TrackState {
                id: r.track.raw(),
                name: r.name,
                kind: match r.kind {
                    Kind::Audio => TrackKind::Audio,
                    Kind::Midi => TrackKind::Midi,
                    Kind::Bus => TrackKind::Bus,
                },
                index: r.index as u32,
                colour: r.colour,
                mute: r.mute,
                solo: r.solo,
                arm: r.arm,
                volume_db,
                pan,
            }
        })
        .collect()
}

fn clips(session: &Session) -> Vec<ClipState> {
    state::clips(session)
        .into_iter()
        .map(|c| ClipState {
            id: c.clip.raw(),
            track: c.track.raw(),
            name: c.name,
            mute: c.mute,
            start: c.start,
            end: c.end,
            notes: c
                .notes
                .iter()
                .map(|n| NoteState {
                    beat: n.beat,
                    length: n.length,
                    pitch: n.note,
                    velocity: n.velocity,
                })
                .collect(),
        })
        .collect()
}

fn devices(session: &mut Session) -> Result<Vec<TrackDevices>> {
    let ids: Vec<TrackId> = state::rows(session).iter().map(|r| r.track).collect();
    let mut out = Vec::with_capacity(ids.len());
    for t in ids {
        let devices = state::devices(session, t)?
            .into_iter()
            .map(|d| {
                let (insert, plugin) = match d.kind {
                    DeviceKind::Instrument { .. } => (None, false),
                    DeviceKind::Insert { insert, plugin } => (Some(insert.raw()), plugin),
                };
                DeviceState {
                    insert,
                    plugin,
                    name: d.name,
                    on: d.on,
                    detail: d.detail,
                    controls: d
                        .controls
                        .iter()
                        .map(|c| ControlState {
                            param: param_of(c.target),
                            label: c.label.clone(),
                            min: c.min,
                            max: c.max,
                            value: c.value,
                            unit: c.unit.clone(),
                            log: c.log,
                            display: c.display(),
                        })
                        .collect(),
                }
            })
            .collect();
        out.push(TrackDevices {
            track: t.raw(),
            devices,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
