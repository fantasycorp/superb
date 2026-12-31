//! The arrangement without pixels: tracks as rows, clips placed in beats
//! with their notes, the bar grid and the playhead, and the two commands a
//! screen sends about them: seek to a beat, move a clip.

use crate::audio::{BeatPosition, Result, TimePosition};
use crate::daw::primitives::session::{ClipSource, MidiNote, Track, TrackKind};
use crate::daw::primitives::{ClipId, TrackId};
use crate::daw::session::Session;
use crate::daw::{clip, transport};

/// A track's row: one per track that is not archived, top to bottom.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// The track.
    pub track: TrackId,
    /// Its name.
    pub name: String,
    /// Audio or MIDI.
    pub kind: TrackKind,
    /// Its index among all tracks, archived ones included (for colour
    /// cycling).
    pub index: usize,
    /// Its colour as `0xRRGGBB`, if set.
    pub colour: Option<u32>,
    /// Muted.
    pub mute: bool,
    /// Soloed.
    pub solo: bool,
    /// Armed for recording.
    pub arm: bool,
}

/// A clip as placed on the arrangement, in beats.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    /// The clip.
    pub clip: ClipId,
    /// Its track.
    pub track: TrackId,
    /// The track's row (index into [`rows`]).
    pub row: usize,
    /// Its name.
    pub name: String,
    /// The track's index among all tracks.
    pub index: usize,
    /// The track's colour.
    pub colour: Option<u32>,
    /// Muted.
    pub mute: bool,
    /// Its first beat.
    pub start: f64,
    /// The beat it ends on.
    pub end: f64,
    /// A MIDI clip's notes, beats relative to the clip's start; empty for
    /// audio.
    pub notes: Vec<MidiNote>,
}

pub(crate) fn beat_of(session: &Session, at: TimePosition) -> f64 {
    session.memory.tempo_map().samples_to_beat(at).beats()
}

pub(crate) fn live_tracks(session: &Session) -> impl Iterator<Item = (usize, &Track)> {
    session
        .memory
        .tracks()
        .iter()
        .enumerate()
        .filter(|(_, t)| !t.state.archived)
}

/// The rows, top to bottom, one per track that is not archived.
pub fn rows(session: &Session) -> Vec<Row> {
    live_tracks(session)
        .map(|(index, t)| Row {
            track: t.id(),
            name: t.name.clone(),
            kind: t.kind,
            index,
            colour: t.color,
            mute: t.state.mute,
            solo: t.state.solo,
            arm: t.state.arm,
        })
        .collect()
}

/// Every clip that is not archived, in row order.
pub fn clips(session: &Session) -> Vec<Clip> {
    let mut out = Vec::new();
    for (row, (index, t)) in live_tracks(session).enumerate() {
        for c in t.clips().iter().filter(|c| !c.state.archived) {
            let notes = match &c.source {
                ClipSource::Midi { notes } => notes.clone(),
                _ => Vec::new(),
            };
            out.push(Clip {
                clip: c.id(),
                track: t.id(),
                row,
                name: c.name.clone(),
                index,
                colour: t.color,
                mute: c.state.mute,
                start: beat_of(session, c.start()),
                end: beat_of(session, c.end()),
                notes,
            });
        }
    }
    out
}

/// The beat the last clip ends on (zero for an empty session).
pub fn end(session: &Session) -> f64 {
    beat_of(session, session.memory.end_position())
}

/// The playhead, in beats.
pub fn playhead(session: &Session) -> f64 {
    beat_of(session, transport::playhead(session))
}

/// Beats in a bar, from the meter at the start (at least one).
pub fn beats_per_bar(session: &Session) -> u32 {
    u32::from(
        session
            .memory
            .tempo_map()
            .meter_at(BeatPosition::ZERO)
            .numerator(),
    )
    .max(1)
}

/// Moves the playhead to `beat`, through the tempo map.
///
/// Made of: `transport::seek`.
pub fn seek(session: &mut Session, beat: f64) -> Result<()> {
    let to = session
        .memory
        .tempo_map()
        .beat_to_samples(BeatPosition::new(beat.max(0.0)));
    transport::seek(session, to)
}

/// Moves `clip` to `track`, starting at `beat`: one undo step.
///
/// Made of: `clip::move_to`.
pub fn move_clip(session: &mut Session, clip: ClipId, track: TrackId, beat: f64) -> Result<()> {
    let at = session
        .memory
        .tempo_map()
        .beat_to_samples(BeatPosition::new(beat.max(0.0)));
    clip::move_to(session, clip, track, at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daw::session;
    use crate::daw::state::tests::daw;

    #[test]
    fn rows_and_clips_are_in_beats() {
        let (mut set, bass, keys) = daw();
        let rows = rows(&set);
        assert_eq!((rows[0].track, rows[1].track), (bass, keys));
        let clips = clips(&set);
        assert_eq!(clips.len(), 2);
        assert_eq!((clips[0].start, clips[0].end), (0.0, 4.0));
        assert_eq!(clips[0].notes.len(), 5);
        assert_eq!(end(&set), 4.0);
        assert_eq!(beats_per_bar(&set), 4);

        seek(&mut set, 6.0).unwrap();
        assert_eq!(playhead(&set), 6.0);
        move_clip(&mut set, clips[0].clip, keys, 2.0).unwrap();
        let moved = super::clips(&set);
        assert!(moved
            .iter()
            .any(|c| c.clip == clips[0].clip && c.track == keys && c.start == 2.0));
        session::undo(&mut set).unwrap();
        assert_eq!(super::clips(&set)[0].start, 0.0);
        let _ = std::fs::remove_dir_all(&set.folder);
    }
}
