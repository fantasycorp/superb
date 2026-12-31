//! How far a long operation has got, and a way to stop it.
//!
//! A [`Progress`] is a small shared handle: the operation that runs (a
//! bounce, a stem set, an import, a plugin scan) moves it forward, and
//! any other thread holding a clone reads how far it is and may cancel it.
//! The operation looks at the cancel flag between its steps and, once it
//! is set, stops with [`SuperbError::Cancelled`] and leaves nothing half
//! written behind. Nothing here blocks or allocates after [`Progress::new`],
//! so a UI timer can read it as often as it likes.
//!
//! ```
//! use superb::audio::{Progress, SuperbError};
//!
//! let progress = Progress::new();
//! let seen_by_the_ui = progress.clone();
//! progress.start(4);
//! progress.advance(1);
//! assert_eq!((seen_by_the_ui.done(), seen_by_the_ui.total()), (1, 4));
//! assert_eq!(seen_by_the_ui.fraction(), Some(0.25));
//! assert!(progress.check().is_ok());
//! seen_by_the_ui.cancel();
//! assert_eq!(progress.check(), Err(SuperbError::Cancelled));
//! ```

use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use crate::audio::{Result, SuperbError};

/// A shared handle on one long operation: how much of it is done, out of
/// how much, and whether it has been asked to stop. Clones share the same
/// operation; two handles are equal when they are clones of one another.
///
/// The unit of `done` and `total` is the operation's own: frames for a
/// bounce or a stem set, steps for an import, bundles for a plugin scan.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    shared: Arc<Shared>,
}

#[derive(Debug, Default)]
struct Shared {
    cancelled: AtomicBool,
    done: AtomicU64,
    total: AtomicU64,
}

impl Progress {
    /// A fresh handle: nothing done, no total yet, not cancelled.
    pub fn new() -> Self {
        Self::default()
    }

    /// Asks the operation to stop at its next step. It returns
    /// [`SuperbError::Cancelled`]. A cancelled handle stays cancelled; use a
    /// new one for the next operation.
    pub fn cancel(&self) {
        self.shared.cancelled.store(true, Ordering::Relaxed);
    }

    /// Whether [`cancel`](Self::cancel) has been called.
    pub fn is_cancelled(&self) -> bool {
        self.shared.cancelled.load(Ordering::Relaxed)
    }

    /// How much is done, in the operation's unit.
    pub fn done(&self) -> u64 {
        self.shared.done.load(Ordering::Relaxed)
    }

    /// How much there is to do, in the operation's unit; zero until the
    /// operation knows.
    pub fn total(&self) -> u64 {
        self.shared.total.load(Ordering::Relaxed)
    }

    /// `done / total`, from 0 to 1; `None` until the total is known.
    pub fn fraction(&self) -> Option<f32> {
        let total = self.total();
        (total > 0).then(|| (self.done().min(total) as f64 / total as f64) as f32)
    }

    /// Starts counting an operation of `total` units: nothing done yet.
    /// Called by the operation itself; leaves the cancel flag as it is, so
    /// a cancel that came first still stops it.
    pub fn start(&self, total: u64) {
        self.shared.done.store(0, Ordering::Relaxed);
        self.shared.total.store(total, Ordering::Relaxed);
    }

    /// Records `units` more done.
    pub fn advance(&self, units: u64) {
        self.shared.done.fetch_add(units, Ordering::Relaxed);
    }

    /// `Err(SuperbError::Cancelled)` once [`cancel`](Self::cancel) has been
    /// called; the operation calls this between its steps.
    pub fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(SuperbError::Cancelled)
        } else {
            Ok(())
        }
    }
}

impl PartialEq for Progress {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.shared, &other.shared)
    }
}

/// [`Progress::check`] on an optional handle: `Ok` when there is none.
#[cfg_attr(not(feature = "daw"), allow(dead_code))]
pub(crate) fn check(progress: Option<&Progress>) -> Result<()> {
    progress.map_or(Ok(()), Progress::check)
}

/// [`Progress::start`] on an optional handle.
#[cfg_attr(not(feature = "daw"), allow(dead_code))]
pub(crate) fn start(progress: Option<&Progress>, total: u64) {
    if let Some(progress) = progress {
        progress.start(total);
    }
}

/// [`Progress::advance`] on an optional handle.
#[cfg_attr(not(feature = "daw"), allow(dead_code))]
pub(crate) fn advance(progress: Option<&Progress>, units: u64) {
    if let Some(progress) = progress {
        progress.advance(units);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clones_share_one_operation() {
        let a = Progress::new();
        let b = a.clone();
        assert_eq!(a, b);
        assert_ne!(a, Progress::new());
        assert_eq!(b.fraction(), None, "no total yet");
        a.start(10);
        a.advance(3);
        assert_eq!((b.done(), b.total()), (3, 10));
        a.advance(20);
        assert_eq!(b.fraction(), Some(1.0), "never past the end");
        assert!(check(Some(&a)).is_ok() && check(None).is_ok());
        b.cancel();
        assert!(a.is_cancelled());
        assert_eq!(check(Some(&a)), Err(SuperbError::Cancelled));
        a.start(5);
        assert!(a.is_cancelled(), "starting again does not undo a cancel");
    }
}
