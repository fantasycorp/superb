//! A DAW screen's state and commands, in plain Rust with no pixels and no
//! UI dependency: what any Rust UI (egui, iced, Slint, a plugin editor, a
//! terminal) reads from a [`Session`] and calls to change it.
//!
//! Everything a screen has to agree with the engine about lives here, so it
//! is written once and tested without a window: the transport and its
//! position as bars.beats.16ths, the arrangement in beats (rows, clips,
//! notes, the playhead), seeking and moving a clip (one undo step), a
//! device's controls with their curve and display text, meter fall-off,
//! the browser's items, which track is selected. Sizes, colours, fonts and
//! layout belong to the renderer. Pixel maths for Rust renderers (beats to
//! x, hit-testing, a snapping clip drag) is the optional `geometry`
//! module (feature `geometry`); `superb::bridge` (feature
//! `bridge`) sends this state to a React screen instead.
//!
//! | piece | what it gives |
//! |---|---|
//! | [`Transport`] | play state, loop, click, tempo, meter, position as bars.beats.16ths; play, pause, stop (twice rewinds), record, tempo |
//! | [`rows`], [`clips`], [`playhead`], [`end`], [`beats_per_bar`] | the arrangement in beats |
//! | [`seek`], [`move_clip`] | move the playhead to a beat; move a clip to a track and beat in one undo step |
//! | [`devices`] | a track's instrument and inserts, each a [`Device`] with [`Control`]s (range, curve, display, set) |
//! | [`Meter`] | a track's level as 0..1 with fall-off |
//! | [`Library`] | the browser's items: the built-in instrument and effects, and scanned plugins |
//! | [`Selection`] | the selected track, kept valid as tracks come and go |
//!
//! ```
//! use superb::prelude::*;
//! use superb::sequence;
//! use superb::state::{self, Transport};
//!
//! let mut set = session::new()?;
//! let bass = track::add(&mut set, "Bass", TrackKind::Midi)?;
//! track::instrument(&mut set, bass, Instrument::Subtractive)?;
//! clip::add(&mut set, bass, sequence::notes("C2 . C2 Eb2 . G2 . Bb1", 0.5)?, TimePosition::ZERO)?;
//!
//! let clips = state::clips(&set);
//! assert_eq!((clips[0].start, clips[0].end), (0.0, 4.0)); // eight eighths
//! state::seek(&mut set, 4.0)?;
//! assert_eq!(Transport::read(&set).position.to_string(), "2.1.1");
//! state::move_clip(&mut set, clips[0].clip, bass, 2.0)?; // one undo step
//! # let _ = std::fs::remove_dir_all(&set.folder);
//! # Ok::<(), SuperbError>(())
//! ```

mod arrangement;
mod devices;
#[cfg(feature = "geometry")]
pub mod geometry;
mod library;
mod meter;
mod transport;

pub use arrangement::{beats_per_bar, clips, end, move_clip, playhead, rows, seek, Clip, Row};
pub use devices::{devices, Control, Device, DeviceKind, Target};
pub use library::{add_track, Item, ItemKind, Library, Section};
pub use meter::Meter;
pub use transport::{Position, Transport};

use crate::primitives::TrackId;
use crate::session::Session;

/// Which track is selected: the one last chosen while it exists and is not
/// archived, else the first track that is. UI state, not saved with the
/// session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    chosen: Option<TrackId>,
}

impl Selection {
    /// Chooses `track`.
    pub fn select(&mut self, track: TrackId) {
        self.chosen = Some(track);
    }

    /// The selected track in `session`, if there are tracks.
    pub fn track(&self, session: &Session) -> Option<TrackId> {
        let tracks = session.memory.tracks();
        self.chosen
            .filter(|id| tracks.iter().any(|t| t.id() == *id && !t.state.archived))
            .or_else(|| tracks.iter().find(|t| !t.state.archived).map(|t| t.id()))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::primitives::session::{Instrument, TrackKind};
    use crate::primitives::{SampleRate, TimePosition};
    use crate::{clip, sequence, session, track};

    /// The website's DAW session: Bass and Keys, each with a clip at zero.
    pub(crate) fn daw() -> (Session, TrackId, TrackId) {
        let mut set = session::create(session::scratch("state"), SampleRate::HZ_48K, 256).unwrap();
        let bass = track::add(&mut set, "Bass", TrackKind::Midi).unwrap();
        track::instrument(&mut set, bass, Instrument::Subtractive).unwrap();
        clip::add(
            &mut set,
            bass,
            sequence::notes("C2 . C2 Eb2 . G2 . Bb1", 0.5).unwrap(),
            TimePosition::ZERO,
        )
        .unwrap();
        let keys = track::add(&mut set, "Keys", TrackKind::Midi).unwrap();
        track::instrument(&mut set, keys, Instrument::Subtractive).unwrap();
        clip::add(
            &mut set,
            keys,
            sequence::notes("C4+Eb4+G4 - - - Bb3+D4+F4 - - -", 0.5).unwrap(),
            TimePosition::ZERO,
        )
        .unwrap();
        (set, bass, keys)
    }

    #[test]
    fn the_selection_falls_back_to_the_first_live_track() {
        let (mut set, bass, keys) = daw();
        let mut sel = Selection::default();
        assert_eq!(sel.track(&set), Some(bass));
        sel.select(keys);
        assert_eq!(sel.track(&set), Some(keys));
        track::archive(&mut set, keys).unwrap();
        assert_eq!(sel.track(&set), Some(bass));
        let _ = std::fs::remove_dir_all(&set.folder);
    }
}
