//! Writing notes: short text patterns that become the notes of a MIDI clip.
//!
//! Apart from the flows on purpose: nothing here knows a session, and no
//! flow needs it. It returns plain
//! [`MidiNote`]s, the same ones
//! you can write by hand or read from a file, and
//! [`clip::add`](crate::clip::add) places them.
//!
//! ```
//! use superb::prelude::*;
//! use superb::sequence;
//!
//! let mut set = session::new()?;
//! let bass = track::add(&mut set, "Bass", TrackKind::Midi)?;
//! track::instrument(&mut set, bass, Instrument::Subtractive)?;
//! let riff = sequence::notes("C2 . C2 Eb2 . G2 . Bb1", 0.5)?;   // eighth notes
//! clip::add(&mut set, bass, riff, TimePosition::ZERO)?;
//! let _ = std::fs::remove_dir_all(&set.folder);
//! # Ok::<(), SuperbError>(())
//! ```

use crate::primitives::session::MidiNote;
use crate::primitives::{Result, SuperbError};

/// Notes written as text: one step per word, each step `beats` long. A
/// word is a note name with its octave (`C4` is middle C, note 60; `Eb2`,
/// `F#3`, `Bb-1`), several joined by `+` for a chord, `.` for a rest, or
/// `-` to hold the step before one step longer. Velocity 100, channel 0.
///
/// Fails on a word that is none of these, and on a step that is not a
/// positive length.
///
/// ```
/// use superb::sequence;
///
/// let notes = sequence::notes("C2 . Eb2+G2 - Bb1", 0.5)?;
/// assert_eq!(notes.len(), 4);
/// assert_eq!((notes[0].note, notes[0].beat, notes[0].length), (36, 0.0, 0.5));
/// assert_eq!((notes[1].note, notes[1].beat, notes[1].length), (39, 1.0, 1.0)); // held
/// assert_eq!(notes[3].note, 34);
/// assert!(sequence::notes("H2", 0.5).is_err());
/// # Ok::<(), superb::primitives::SuperbError>(())
/// ```
pub fn notes(text: &str, beats: f64) -> Result<Vec<MidiNote>> {
    if !beats.is_finite() || beats <= 0.0 {
        return Err(SuperbError::InvalidArgument {
            what: "each step needs a positive length in beats",
        });
    }
    let mut out: Vec<MidiNote> = Vec::new();
    let mut last_step: Vec<usize> = Vec::new();
    for (step, word) in text.split_whitespace().enumerate() {
        let beat = step as f64 * beats;
        match word {
            "." => last_step.clear(),
            "-" => {
                for &i in &last_step {
                    out[i].length += beats;
                }
            }
            chord => {
                last_step.clear();
                for name in chord.split('+') {
                    last_step.push(out.len());
                    out.push(MidiNote::new(beat, beats, note_number(name)?));
                }
            }
        }
    }
    Ok(out)
}

/// `C4` → 60. Letters A to G, an optional `#` or `b`, an octave from -1 to 9.
fn note_number(name: &str) -> Result<u8> {
    let bad = SuperbError::InvalidArgument {
        what: "a note is a letter A-G, an optional # or b, and an octave (C4 is 60)",
    };
    let mut chars = name.chars();
    let base: i32 = match chars.next() {
        Some('C') => 0,
        Some('D') => 2,
        Some('E') => 4,
        Some('F') => 5,
        Some('G') => 7,
        Some('A') => 9,
        Some('B') => 11,
        _ => return Err(bad),
    };
    let rest = chars.as_str();
    let (shift, octave) = match rest.chars().next() {
        Some('#') => (1, &rest[1..]),
        Some('b') => (-1, &rest[1..]),
        _ => (0, rest),
    };
    let octave: i32 = octave.parse().map_err(|_| bad.clone())?;
    let number = (octave + 1) * 12 + base + shift;
    u8::try_from(number).ok().filter(|n| *n <= 127).ok_or(bad)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pattern_reads_as_rests_holds_and_chords() {
        // A hold after a rest holds nothing; a hold after a chord holds all of it.
        let got = notes(". - C4+E4 - - G4", 0.25).unwrap();
        let want = [(0.5, 0.75, 60), (0.5, 0.75, 64), (1.25, 0.25, 67)];
        assert_eq!(got, want.map(|(b, l, n)| MidiNote::new(b, l, n)));
        assert!(notes("", 1.0).unwrap().is_empty());
    }

    #[test]
    fn a_word_that_is_no_note_is_refused() {
        for bad in ["H2", "C", "C4+", "c4", "C10", "Cb-1", "C#x", "é4"] {
            assert!(notes(bad, 1.0).is_err(), "{bad}");
        }
        for beats in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(notes("C4", beats).is_err(), "{beats}");
        }
        assert_eq!(
            notes("C-1 G9 F#3 Bb-1", 1.0)
                .unwrap()
                .iter()
                .map(|n| n.note)
                .collect::<Vec<_>>(),
            [0, 127, 54, 10]
        );
    }
}
