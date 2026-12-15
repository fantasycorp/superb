//! Note numbers and velocities, checked once.

use core::fmt;

use crate::primitives::{Result, SuperbError};

/// A MIDI note number, `0..=127`: 60 is middle C, 69 is A4 (440 Hz in equal
/// temperament).
///
/// ```
/// use superb::primitives::midi::Pitch;
///
/// assert_eq!(Pitch::new(60)?, Pitch::MIDDLE_C);
/// assert_eq!(Pitch::A4.value(), 69);
/// assert!(Pitch::new(128).is_err());
/// # Ok::<(), superb::primitives::SuperbError>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Pitch(u8);

impl Pitch {
    /// Middle C, note 60.
    pub const MIDDLE_C: Pitch = Pitch(60);
    /// A4, note 69: 440 Hz in equal temperament.
    pub const A4: Pitch = Pitch(69);

    /// A note number in `0..=127`.
    ///
    /// # Errors
    /// [`SuperbError::InvalidArgument`] above 127.
    pub const fn new(note: u8) -> Result<Self> {
        if note > 127 {
            Err(SuperbError::InvalidArgument { what: "pitch" })
        } else {
            Ok(Self(note))
        }
    }

    /// The note number, `0..=127`.
    pub const fn value(self) -> u8 {
        self.0
    }
}

impl TryFrom<u8> for Pitch {
    type Error = SuperbError;
    fn try_from(note: u8) -> Result<Self> {
        Self::new(note)
    }
}

impl fmt::Display for Pitch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// How hard a note is struck, `0..=127`. A note-on with velocity 0 is a
/// note-off.
///
/// ```
/// use superb::primitives::midi::Velocity;
///
/// assert_eq!(Velocity::new(127)?, Velocity::MAX);
/// assert!(Velocity::new(128).is_err());
/// # Ok::<(), superb::primitives::SuperbError>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Velocity(u8);

impl Velocity {
    /// The hardest, 127.
    pub const MAX: Velocity = Velocity(127);

    /// A velocity in `0..=127`.
    ///
    /// # Errors
    /// [`SuperbError::InvalidArgument`] above 127.
    pub const fn new(velocity: u8) -> Result<Self> {
        if velocity > 127 {
            Err(SuperbError::InvalidArgument { what: "velocity" })
        } else {
            Ok(Self(velocity))
        }
    }

    /// The velocity, `0..=127`.
    pub const fn value(self) -> u8 {
        self.0
    }
}

impl TryFrom<u8> for Velocity {
    type Error = SuperbError;
    fn try_from(velocity: u8) -> Result<Self> {
        Self::new(velocity)
    }
}

impl fmt::Display for Velocity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_whole_range_and_nothing_past_it() {
        for n in 0..=127u8 {
            assert_eq!(Pitch::new(n).unwrap().value(), n);
            assert_eq!(Velocity::try_from(n).unwrap().value(), n);
        }
        assert_eq!(
            Pitch::new(128),
            Err(SuperbError::InvalidArgument { what: "pitch" })
        );
        assert!(Velocity::new(200).is_err());
        assert_eq!(Pitch::MIDDLE_C.to_string(), "60");
    }
}
