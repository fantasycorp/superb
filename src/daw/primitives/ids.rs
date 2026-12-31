//! The ids of what a session holds: tracks, buses, sends, clips, markers
//! and inserts. [`IdGenerator`](crate::audio::IdGenerator) makes them.

use crate::audio::ids::define_id;

define_id!(
    /// Identifies a mixer track.
    TrackId,
    "track"
);
define_id!(
    /// Identifies a mixer bus (including the master bus).
    BusId,
    "bus"
);
define_id!(
    /// Identifies a send from a track to a bus.
    SendId,
    "send"
);
define_id!(
    /// Identifies a clip (a placed region of audio or MIDI) on a track.
    ClipId,
    "clip"
);
define_id!(
    /// Identifies a timeline marker in a session.
    MarkerId,
    "marker"
);
define_id!(
    /// Identifies an insert (an effect in a track's chain).
    InsertId,
    "insert"
);
