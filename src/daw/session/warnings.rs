//! What a session wants the application to know, as data.
//!
//! Things that do not stop a call but that a person should hear about (a
//! clip's audio that did not load, recordings a crash left unfinished,
//! state that will not be saved, a plugin that did not load) are written
//! to the log and kept as a [`Warning`] until [`session::warnings`] hands
//! them over. The session keeps a bounded number, so a program that never
//! asks does not grow.
//!
//! [`session::warnings`]: crate::daw::session::warnings

use crate::audio::AudioKey;
use std::collections::VecDeque;
use std::fmt;

use crate::audio::SuperbError;
use crate::daw::primitives::{InsertId, TrackId};

/// Something the application should tell a person about. The call that
/// noticed it carried on; each one is also written to the log.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Warning {
    /// A clip's audio could not be loaded when the session was opened: the
    /// file is missing, unreadable, or at another sample rate. Its clips
    /// play as silence.
    MissingAudio {
        /// The key the clips refer to it by (`audio/vox 1.wav`).
        key: AudioKey,
        /// Why it did not load.
        error: SuperbError,
    },
    /// Recordings a crash left unfinished, found when the session was
    /// opened. `record::recover` places them.
    UnfinishedRecordings {
        /// Their keys (`audio/vox 1.wav`).
        keys: Vec<AudioKey>,
    },
    /// State changed while no state file is named, so it will not survive
    /// reopening the session (`session::state_file`). Said once per session.
    StateNotSaved,
    /// A plugin insert's plugin could not be loaded. The insert stays in
    /// the session, is saved as it was and is left out of the mixer; it is
    /// also in `plugins::missing`.
    PluginMissing {
        /// The insert.
        insert: InsertId,
        /// What the loader said.
        error: SuperbError,
    },
    /// A plugin refused the state saved for it and starts from its
    /// defaults.
    PluginStateRefused {
        /// The insert.
        insert: InsertId,
        /// What the plugin said.
        error: SuperbError,
    },
    /// A plugin could not be loaded a second time for a bounce, so the
    /// bounce was rendered without it.
    PluginLeftOutOfBounce {
        /// The insert.
        insert: InsertId,
        /// What the loader said.
        error: SuperbError,
    },
    /// A track's plugin instrument could not be loaded. The track keeps it
    /// in the memory, is saved as it was, and stays silent.
    InstrumentMissing {
        /// The track.
        track: TrackId,
        /// What the loader said.
        error: SuperbError,
    },
    /// A plugin instrument refused the state saved for it and starts from
    /// its defaults.
    InstrumentStateRefused {
        /// The track.
        track: TrackId,
        /// What the plugin said.
        error: SuperbError,
    },
    /// A plugin instrument could not be loaded a second time for a bounce,
    /// so the bounce was rendered without it.
    InstrumentLeftOutOfBounce {
        /// The track.
        track: TrackId,
        /// What the loader said.
        error: SuperbError,
    },
    /// A plugin asked to be reloaded (its channels, latency or parameter
    /// list changed) and the reload failed; it is left out of the mixer.
    PluginReloadFailed {
        /// What the plugin was: its name.
        plugin: String,
        /// What went wrong.
        error: SuperbError,
    },
    /// `record::recover` left an unfinished recording where it is: its
    /// track is gone, or its file cannot be repaired, read, or is at another
    /// sample rate.
    RecordingNotRecovered {
        /// The recording's key (`audio/vox 1.wav`).
        key: AudioKey,
        /// Why.
        error: SuperbError,
    },
    /// More warnings arrived than the session keeps ([`WARNINGS_KEPT`])
    /// before they were asked for; this many of the oldest were dropped.
    /// Comes first when it comes.
    Dropped {
        /// How many were dropped.
        count: usize,
    },
}

/// How many warnings a session keeps before it drops the oldest.
pub const WARNINGS_KEPT: usize = 64;

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Warning::MissingAudio { key, error } => write!(
                f,
                "{}: not loaded ({error}); its clips play silence",
                key.display()
            ),
            Warning::UnfinishedRecordings { keys } => write!(
                f,
                "{} recording(s) a crash left unfinished; record::recover places them",
                keys.len()
            ),
            Warning::StateNotSaved => f.write_str(
                "state changed with no state file named; it will not survive reopening the session",
            ),
            Warning::PluginMissing { insert, error } => write!(
                f,
                "plugin insert {}: left out of the mixer: {error}",
                insert.raw()
            ),
            Warning::PluginStateRefused { insert, error } => write!(
                f,
                "plugin insert {}: its saved state was refused ({error}); it starts from its defaults",
                insert.raw()
            ),
            Warning::PluginLeftOutOfBounce { insert, error } => write!(
                f,
                "plugin insert {}: left out of the bounce: {error}",
                insert.raw()
            ),
            Warning::InstrumentMissing { track, error } => write!(
                f,
                "track {}: its plugin instrument is left out of the mixer: {error}",
                track.raw()
            ),
            Warning::InstrumentStateRefused { track, error } => write!(
                f,
                "track {}: its plugin instrument refused its saved state ({error}); it starts from its defaults",
                track.raw()
            ),
            Warning::InstrumentLeftOutOfBounce { track, error } => write!(
                f,
                "track {}: its plugin instrument is left out of the bounce: {error}",
                track.raw()
            ),
            Warning::PluginReloadFailed { plugin, error } => {
                write!(f, "{plugin}: asked to be reloaded and could not be ({error})")
            }
            Warning::RecordingNotRecovered { key, error } => {
                write!(f, "{}: not recovered ({error}); left as it is", key.display())
            }
            Warning::Dropped { count } => write!(f, "{count} older warning(s) dropped"),
        }
    }
}

/// The warnings a session holds until they are asked for.
#[derive(Debug, Default)]
pub(crate) struct Warnings {
    queue: VecDeque<Warning>,
    dropped: usize,
}

impl Warnings {
    /// Keeps `warning`, dropping the oldest when [`WARNINGS_KEPT`] are held.
    pub(crate) fn push(&mut self, warning: Warning) {
        if self.queue.len() >= WARNINGS_KEPT {
            self.queue.pop_front();
            self.dropped += 1;
        }
        self.queue.push_back(warning);
    }

    /// Every warning held, oldest first, after a [`Warning::Dropped`] when
    /// any were dropped; the queue is empty afterwards.
    pub(crate) fn take(&mut self) -> Vec<Warning> {
        let mut out = Vec::with_capacity(self.queue.len() + 1);
        if self.dropped > 0 {
            out.push(Warning::Dropped {
                count: std::mem::take(&mut self.dropped),
            });
        }
        out.extend(self.queue.drain(..));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_queue_is_bounded_and_says_what_it_dropped() {
        let mut warnings = Warnings::default();
        assert!(warnings.take().is_empty());
        for _ in 0..WARNINGS_KEPT + 5 {
            warnings.push(Warning::StateNotSaved);
        }
        warnings.push(Warning::UnfinishedRecordings { keys: vec![] });
        let taken = warnings.take();
        assert_eq!(taken.len(), WARNINGS_KEPT + 1);
        assert_eq!(taken[0], Warning::Dropped { count: 6 });
        assert_eq!(
            taken.last(),
            Some(&Warning::UnfinishedRecordings { keys: vec![] }),
            "the newest is kept"
        );
        assert!(warnings.take().is_empty(), "taking empties it");
        assert!(taken[0].to_string().contains("6 older"));
    }
}
