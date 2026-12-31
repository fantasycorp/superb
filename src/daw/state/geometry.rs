//! Pixel geometry for the arrangement, with nothing drawn: beats to x,
//! rows and clips as rectangles, what a point hits and a clip drag that
//! snaps to the beat grid. Feature `geometry`.
//!
//! Plain `f32` in the caller's pixels, relative to the top-left corner of
//! the area the caller gives a component ([`Rect`], [`Point`]). A React
//! screen over `superb::daw::bridge` does this maths in TypeScript instead;
//! this module is for Rust renderers (egui, iced, a plugin editor).
//!
//! ```
//! use superb::daw::*;
//! use superb::daw::state::geometry::{Arrangement, Hit, Point};
//! use superb::daw::state::{Selection, Transport};
//!
//! let mut set = session::new()?;
//! let bass = track::add(&mut set, "Bass", TrackKind::Midi)?;
//! track::instrument(&mut set, bass, Instrument::Subtractive)?;
//! clip::add(&mut set, bass, sequence::notes("C2 . C2 Eb2 . G2 . Bb1", 0.5)?, TimePosition::ZERO)?;
//!
//! let lanes = Arrangement::default(); // 28 px a beat, 58 px a row, 170 px of headers
//! let mut selection = Selection::default();
//! let at = Point::new(lanes.x_of(4.0), 10.0); // on the ruler, at beat 4
//! assert_eq!(lanes.hit(&set, at), Hit::Ruler { beat: 4.0 });
//! lanes.click(&mut set, &mut selection, at)?; // seeks
//! assert_eq!(Transport::read(&set).position.to_string(), "2.1.1");
//! # let _ = std::fs::remove_dir_all(&set.folder);
//! # Ok::<(), SuperbError>(())
//! ```

use crate::audio::{BeatPosition, Result, TimePosition};
use crate::daw::primitives::session::TrackKind;
use crate::daw::primitives::{ClipId, TrackId};
use crate::daw::session::Session;

use super::arrangement::{self as state, live_tracks};
use super::Selection;

/// A point in the caller's pixels, relative to a component's area.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    /// Rightwards from the area's left edge.
    pub x: f32,
    /// Downwards from the area's top edge.
    pub y: f32,
}

impl Point {
    /// The point `(x, y)`.
    pub const fn new(x: f32, y: f32) -> Point {
        Point { x, y }
    }
}

/// A rectangle in the caller's pixels: top-left corner and size.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

impl Rect {
    /// The rectangle at `(x, y)` of size `w` × `h`.
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    /// Right edge.
    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    /// Bottom edge.
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    /// Whether `p` is inside (left and top edges included).
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.x < self.right() && p.y >= self.y && p.y < self.bottom()
    }
}

/// The arrangement's sizes, and its maths for a session: where every row,
/// clip, note and grid line is, and what a point hits. Coordinates are
/// relative to the arrangement's top-left corner; the content is
/// [`Arrangement::size`] big, so scroll it however the renderer likes.
///
/// The left [`header_width`](Arrangement::header_width) pixels are track
/// headers, the top [`ruler_height`](Arrangement::ruler_height) pixels the
/// ruler; beat 0 is at `x = header_width`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arrangement {
    /// Pixels a beat.
    pub px_per_beat: f32,
    /// Height of a track's row.
    pub row_height: f32,
    /// Width of the track headers on the left.
    pub header_width: f32,
    /// Height of the ruler on top.
    pub ruler_height: f32,
    /// Empty beats shown after the last clip.
    pub tail_beats: f64,
    /// Beats shown at least.
    pub min_beats: f64,
}

impl Default for Arrangement {
    fn default() -> Self {
        Arrangement {
            px_per_beat: 28.0,
            row_height: 58.0,
            header_width: 170.0,
            ruler_height: 22.0,
            tail_beats: 16.0,
            min_beats: 64.0,
        }
    }
}

/// A vertical grid line, at every beat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridLine {
    /// Its x.
    pub x: f32,
    /// The beat it is on.
    pub beat: u32,
    /// The bar's number from 1 when the line starts a bar, else `None`.
    pub bar: Option<u32>,
}

/// One track's row.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// The track.
    pub track: TrackId,
    /// Its name.
    pub name: String,
    /// MIDI, audio or bus.
    pub kind: TrackKind,
    /// The track's place among all tracks (archived ones included), for a
    /// palette when it has no colour.
    pub index: usize,
    /// The track's own colour as `0xRRGGBB`, if it has one.
    pub colour: Option<u32>,
    /// Muted.
    pub mute: bool,
    /// Soloed.
    pub solo: bool,
    /// The header on the left.
    pub header: Rect,
    /// The lane the clips sit in.
    pub lane: Rect,
}

/// One clip where it is drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipView {
    /// The clip.
    pub clip: ClipId,
    /// Its track.
    pub track: TrackId,
    /// Its name.
    pub name: String,
    /// Where it is.
    pub rect: Rect,
    /// Its track's row index and colour, as in [`Row`].
    pub index: usize,
    /// Its track's colour as `0xRRGGBB`, if it has one.
    pub colour: Option<u32>,
    /// Muted.
    pub mute: bool,
    /// A MIDI clip's notes, low notes lower, inside `rect`.
    pub notes: Vec<Rect>,
}

/// What a point is on, top-most first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    /// The ruler, at a beat (not snapped).
    Ruler {
        /// The beat under the point.
        beat: f64,
    },
    /// A track's header.
    Header {
        /// The track.
        track: TrackId,
    },
    /// A clip.
    Clip {
        /// The clip.
        clip: ClipId,
        /// Its track.
        track: TrackId,
    },
    /// An empty part of a track's lane.
    Lane {
        /// The track.
        track: TrackId,
        /// The beat under the point.
        beat: f64,
    },
    /// Nothing.
    Nothing,
}

impl Arrangement {
    /// Beats shown: the last clip's end plus [`tail_beats`](Self::tail_beats),
    /// at least [`min_beats`](Self::min_beats).
    pub fn beats(&self, session: &Session) -> f64 {
        (state::end(session) + self.tail_beats).max(self.min_beats)
    }

    /// The content's width and height.
    pub fn size(&self, session: &Session) -> (f32, f32) {
        let rows = live_tracks(session).count().max(1) as f32;
        (
            self.x_of(self.beats(session)),
            self.ruler_height + rows * self.row_height,
        )
    }

    /// The x of a beat.
    pub fn x_of(&self, beat: f64) -> f32 {
        self.header_width + beat as f32 * self.px_per_beat
    }

    /// The beat at an x (zero left of the lanes).
    pub fn beat_at(&self, x: f32) -> f64 {
        f64::from(((x - self.header_width) / self.px_per_beat).max(0.0))
    }

    /// The session time at an x, through the tempo map.
    pub fn time_at(&self, session: &Session, x: f32) -> TimePosition {
        session
            .memory
            .tempo_map()
            .beat_to_samples(BeatPosition::new(self.beat_at(x)))
    }

    /// The ruler's rectangle (over the lanes, not the headers).
    pub fn ruler(&self, session: &Session) -> Rect {
        let (w, _) = self.size(session);
        Rect::new(
            self.header_width,
            0.0,
            w - self.header_width,
            self.ruler_height,
        )
    }

    /// A line at every beat; lines that start a bar carry its number.
    pub fn grid(&self, session: &Session) -> Vec<GridLine> {
        let per_bar = state::beats_per_bar(session);
        (0..self.beats(session) as u32)
            .map(|beat| GridLine {
                x: self.x_of(f64::from(beat)),
                beat,
                bar: beat.is_multiple_of(per_bar).then_some(beat / per_bar + 1),
            })
            .collect()
    }

    /// The rows, top to bottom, one per track that is not archived.
    pub fn rows(&self, session: &Session) -> Vec<Row> {
        let (w, _) = self.size(session);
        state::rows(session)
            .into_iter()
            .enumerate()
            .map(|(row, r)| {
                let top = self.row_top(row);
                Row {
                    track: r.track,
                    name: r.name,
                    kind: r.kind,
                    index: r.index,
                    colour: r.colour,
                    mute: r.mute,
                    solo: r.solo,
                    header: Rect::new(0.0, top, self.header_width, self.row_height - 1.0),
                    lane: Rect::new(
                        self.header_width,
                        top,
                        w - self.header_width,
                        self.row_height - 1.0,
                    ),
                }
            })
            .collect()
    }

    fn row_top(&self, row: usize) -> f32 {
        self.ruler_height + row as f32 * self.row_height
    }

    fn clip_rect(&self, row: usize, start: f64, end: f64) -> Rect {
        let x = self.x_of(start);
        Rect::new(
            x,
            self.row_top(row) + 3.0,
            self.x_of(end) - x,
            self.row_height - 7.0,
        )
    }

    /// Every clip that is not archived, in row order.
    pub fn clips(&self, session: &Session) -> Vec<ClipView> {
        state::clips(session)
            .into_iter()
            .map(|c| {
                let rect = self.clip_rect(c.row, c.start, c.end);
                let notes = if c.notes.is_empty() {
                    Vec::new()
                } else {
                    let low = c.notes.iter().map(|n| n.note).min().unwrap_or(0);
                    let high = c.notes.iter().map(|n| n.note).max().unwrap_or(127);
                    let span = f32::from(high - low).max(12.0);
                    let (top, bottom) = (rect.y + 16.0, rect.bottom() - 4.0);
                    c.notes
                        .iter()
                        .map(|n| {
                            let x = self.x_of(c.start + n.beat);
                            let w = (n.length as f32 * self.px_per_beat - 1.0).max(1.0);
                            let y = bottom - f32::from(n.note - low) / span * (bottom - top);
                            Rect::new(x, y - 1.5, w, 3.0)
                        })
                        .collect()
                };
                ClipView {
                    clip: c.clip,
                    track: c.track,
                    name: c.name,
                    rect,
                    index: c.index,
                    colour: c.colour,
                    mute: c.mute,
                    notes,
                }
            })
            .collect()
    }

    /// The playhead's x.
    pub fn playhead_x(&self, session: &Session) -> f32 {
        self.x_of(state::playhead(session))
    }

    /// What `at` is on.
    pub fn hit(&self, session: &Session, at: Point) -> Hit {
        if at.x < 0.0 || at.y < 0.0 {
            return Hit::Nothing;
        }
        if at.y < self.ruler_height {
            return if at.x >= self.header_width {
                Hit::Ruler {
                    beat: self.beat_at(at.x),
                }
            } else {
                Hit::Nothing
            };
        }
        if let Some(c) = self
            .clips(session)
            .iter()
            .rev()
            .find(|c| c.rect.contains(at))
        {
            return Hit::Clip {
                clip: c.clip,
                track: c.track,
            };
        }
        match self.track_at(session, at.y) {
            Some(track) if at.x < self.header_width => Hit::Header { track },
            Some(track) => Hit::Lane {
                track,
                beat: self.beat_at(at.x),
            },
            None => Hit::Nothing,
        }
    }

    /// The track whose row is at `y`.
    pub fn track_at(&self, session: &Session, y: f32) -> Option<TrackId> {
        if y < self.ruler_height {
            return None;
        }
        let row = ((y - self.ruler_height) / self.row_height) as usize;
        live_tracks(session).nth(row).map(|(_, t)| t.id())
    }

    /// What a click does: on the ruler, moves the playhead to the nearest
    /// beat; on a header, a clip or a lane, selects the track.
    pub fn click(&self, session: &mut Session, selection: &mut Selection, at: Point) -> Result<()> {
        match self.hit(session, at) {
            Hit::Ruler { beat } => state::seek(session, beat.round()),
            Hit::Header { track } | Hit::Clip { track, .. } | Hit::Lane { track, .. } => {
                selection.select(track);
                Ok(())
            }
            Hit::Nothing => Ok(()),
        }
    }
}

/// Moving a clip with the pointer: [`begin`](ClipDrag::begin) on a press,
/// [`update`](ClipDrag::update) as it moves, [`preview`](ClipDrag::preview)
/// to draw where the clip would land, [`finish`](ClipDrag::finish) on
/// release. The clip snaps to whole beats unless the update says `free`,
/// moves to the track under the pointer, and the session changes once, at
/// the end, as one undo step.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClipDrag {
    grab: Option<Grab>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Grab {
    clip: ClipId,
    from_track: TrackId,
    from_beat: f64,
    /// Pointer beat minus the clip's start beat when grabbed.
    offset: f64,
    to_track: TrackId,
    to_beat: f64,
    rect: Rect,
}

impl ClipDrag {
    /// Grabs the clip under `at`. False (and nothing grabbed) when there is
    /// none.
    pub fn begin(&mut self, lanes: &Arrangement, session: &Session, at: Point) -> bool {
        self.grab = None;
        let clips = lanes.clips(session);
        let Some(c) = clips.iter().rev().find(|c| c.rect.contains(at)) else {
            return false;
        };
        let from_beat = lanes.beat_at(c.rect.x);
        self.grab = Some(Grab {
            clip: c.clip,
            from_track: c.track,
            from_beat,
            offset: lanes.beat_at(at.x) - from_beat,
            to_track: c.track,
            to_beat: from_beat,
            rect: c.rect,
        });
        true
    }

    /// Follows the pointer: snapped to the nearest beat, or not when `free`.
    pub fn update(&mut self, lanes: &Arrangement, session: &Session, at: Point, free: bool) {
        let Some(g) = self.grab.as_mut() else {
            return;
        };
        let raw = (f64::from((at.x - lanes.header_width) / lanes.px_per_beat) - g.offset).max(0.0);
        g.to_beat = if free { raw } else { raw.round() };
        g.to_track = lanes.track_at(session, at.y).unwrap_or(g.to_track);
        let row = live_tracks(session)
            .position(|(_, t)| t.id() == g.to_track)
            .unwrap_or(0);
        let w = g.rect.w;
        g.rect = lanes.clip_rect(row, g.to_beat, g.to_beat);
        g.rect.w = w;
    }

    /// The clip being moved, if any.
    pub fn clip(&self) -> Option<ClipId> {
        self.grab.map(|g| g.clip)
    }

    /// Where the clip would land: its id and rectangle.
    pub fn preview(&self) -> Option<(ClipId, Rect)> {
        self.grab.map(|g| (g.clip, g.rect))
    }

    /// Drops the clip: `clip::move_to` when it moved (one undo step).
    /// True when the session changed.
    pub fn finish(&mut self, session: &mut Session) -> Result<bool> {
        let Some(g) = self.grab.take() else {
            return Ok(false);
        };
        if g.to_beat == g.from_beat && g.to_track == g.from_track {
            return Ok(false);
        }
        state::move_clip(session, g.clip, g.to_track, g.to_beat)?;
        Ok(true)
    }

    /// Lets go without changing anything.
    pub fn cancel(&mut self) {
        self.grab = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daw::session;
    use crate::daw::state::tests::daw;

    #[test]
    fn rects_contain_their_top_left_edges() {
        assert!(Rect::new(0.0, 0.0, 10.0, 10.0).contains(Point::new(0.0, 9.9)));
        assert!(!Rect::new(0.0, 0.0, 10.0, 10.0).contains(Point::new(10.0, 5.0)));
    }

    #[test]
    fn rows_clips_and_the_grid_follow_the_sizes() {
        let (set, bass, keys) = daw();
        let lanes = Arrangement::default();
        let rows = lanes.rows(&set);
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].track, rows[1].track), (bass, keys));
        assert_eq!(rows[1].header, Rect::new(0.0, 22.0 + 58.0, 170.0, 57.0));
        let clips = lanes.clips(&set);
        assert_eq!(clips.len(), 2);
        assert_eq!(clips[0].rect.x, 170.0);
        assert_eq!(
            clips[0].rect.w,
            4.0 * 28.0,
            "eight eighth notes are four beats"
        );
        assert_eq!(clips[0].notes.len(), 5);
        let low = clips[0].notes.iter().map(|n| n.y).fold(f32::MIN, f32::max);
        assert_eq!(clips[0].notes[4].y, low, "Bb1 is the lowest note");
        let grid = lanes.grid(&set);
        assert_eq!(grid.len(), 64);
        assert_eq!((grid[4].bar, grid[5].bar), (Some(2), None));
        assert_eq!(lanes.size(&set), (170.0 + 64.0 * 28.0, 22.0 + 2.0 * 58.0));
        let _ = std::fs::remove_dir_all(&set.folder);
    }

    #[test]
    fn hits_and_clicks() {
        let (mut set, bass, keys) = daw();
        let lanes = Arrangement::default();
        let mut sel = Selection::default();
        assert_eq!(
            lanes.hit(&set, Point::new(170.0 + 10.0 * 28.0, 5.0)),
            Hit::Ruler { beat: 10.0 }
        );
        assert_eq!(lanes.hit(&set, Point::new(5.0, 5.0)), Hit::Nothing);
        assert_eq!(
            lanes.hit(&set, Point::new(20.0, 100.0)),
            Hit::Header { track: keys }
        );
        let clip = set.memory.track(bass).unwrap().clips()[0].id();
        assert_eq!(
            lanes.hit(&set, Point::new(200.0, 40.0)),
            Hit::Clip { clip, track: bass }
        );
        assert_eq!(
            lanes.hit(&set, Point::new(170.0 + 20.0 * 28.0, 100.0)),
            Hit::Lane {
                track: keys,
                beat: 20.0
            }
        );
        assert_eq!(lanes.hit(&set, Point::new(200.0, 500.0)), Hit::Nothing);

        // A click on the ruler at x = 450 seeks to beat 10, the nearest.
        lanes
            .click(&mut set, &mut sel, Point::new(450.0, 5.0))
            .unwrap();
        assert_eq!(lanes.playhead_x(&set), lanes.x_of(10.0));
        lanes
            .click(&mut set, &mut sel, Point::new(20.0, 100.0))
            .unwrap();
        assert_eq!(sel.track(&set), Some(keys));
        let _ = std::fs::remove_dir_all(&set.folder);
    }

    #[test]
    fn a_drag_moves_a_clip_on_the_grid_in_one_undo_step() {
        let (mut set, bass, keys) = daw();
        let lanes = Arrangement::default();
        let clip = set.memory.track(bass).unwrap().clips()[0].id();
        let mut drag = ClipDrag::default();
        assert!(!drag.begin(&lanes, &set, Point::new(170.0 + 30.0 * 28.0, 40.0)));
        assert!(drag.begin(&lanes, &set, Point::new(200.0, 40.0)));

        // 30 px is just over a beat: it snaps to one.
        drag.update(&lanes, &set, Point::new(230.0, 40.0), false);
        let (id, rect) = drag.preview().unwrap();
        assert_eq!((id, rect.x, rect.w), (clip, 170.0 + 28.0, 4.0 * 28.0));
        assert!(drag.finish(&mut set).unwrap());
        assert_eq!(drag.preview(), None);
        let start = set.memory.clip(clip).unwrap().start();
        let one = set
            .memory
            .tempo_map()
            .beat_to_samples(BeatPosition::new(1.0));
        assert_eq!(start, one);
        session::undo(&mut set).unwrap();
        assert_eq!(set.memory.clip(clip).unwrap().start(), TimePosition::ZERO);

        // Down a row and free of the grid: to Keys, at 0.5 beats.
        drag.begin(&lanes, &set, Point::new(200.0, 40.0));
        drag.update(&lanes, &set, Point::new(214.0, 100.0), true);
        assert!(drag.finish(&mut set).unwrap());
        assert!(set.memory.track(keys).unwrap().clip(clip).is_some());

        // A drag that ends where it began changes nothing.
        let undo_depth = set.history.undo_len();
        drag.begin(&lanes, &set, Point::new(214.0, 100.0));
        drag.update(&lanes, &set, Point::new(214.0, 100.0), true);
        assert!(!drag.finish(&mut set).unwrap());
        assert_eq!(set.history.undo_len(), undo_depth);
        let _ = std::fs::remove_dir_all(&set.folder);
    }
}
