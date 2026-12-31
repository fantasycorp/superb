//! Where a [`Processor`](super::Processor) puts the notes it sends to the
//! host.

use crate::plugin::voice::Event;

/// The notes, controllers, pitch bend and pressure a plugin sends in one
/// block, each at its frame. The host makes one, hands it to
/// [`Processor::process_notes`](super::Processor::process_notes) and reads
/// [`events`](Self::events) afterwards. Its room is fixed when it is made,
/// so sending never allocates.
///
/// It remembers which notes are sounding, and keeps three promises whatever
/// the plugin does, so nothing downstream is left hanging:
///
/// - Every note-on it takes gets its note-off. There is always room left
///   for one: a note-on that would use it up is refused, and
///   [`release_all`](Self::release_all) ends everything still sounding.
/// - Notes pair up. A note-on for a note already sounding ends that one
///   first, and a note-off for a note it did not start goes nowhere.
/// - Frames never go backwards. Something sent for an earlier frame than
///   the last lands with the last, so send in the order you want to hear.
///
/// ```
/// use superb::plugin::{Event, NoteOutput};
///
/// let mut notes = NoteOutput::with_capacity(64);
/// notes.start(256);
/// assert!(notes.note_on(10, 60, 0.8, 0));
/// notes.note_off(20, 64, 0); // never started: dropped
/// assert_eq!(notes.events(), [Event::note_on(10, 60, 0.8)]);
///
/// notes.start(256); // the next block: 60 is still sounding
/// notes.release_all(0);
/// assert_eq!(notes.events(), [Event::note_off(0, 60)]);
/// ```
#[derive(Clone, Debug)]
pub struct NoteOutput {
    events: Vec<Event>,
    /// Most events in a block. Kept apart from the vector's own capacity,
    /// which may be more.
    capacity: usize,
    /// A bit per note number, for each channel.
    sounding: [u128; 16],
    /// The sounding notes the plugin made up, rather than let through.
    own: [u128; 16],
    /// How many notes are sounding.
    count: usize,
    /// Frames in the block.
    frames: u32,
    /// The frame in the block that callers count from.
    base: u32,
    /// The frame of the last event sent.
    last: u32,
    /// What is sent now answers an incoming event.
    answering: bool,
    /// End everything when the next block starts.
    ending: bool,
}

impl Default for NoteOutput {
    /// An output with no room: it takes nothing and allocates nothing.
    fn default() -> Self {
        Self::with_capacity(0)
    }
}

impl NoteOutput {
    /// An output for up to `capacity` events a block. Allocates.
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            events: Vec::with_capacity(capacity),
            capacity,
            sounding: [0; 16],
            own: [0; 16],
            count: 0,
            frames: u32::MAX,
            base: 0,
            last: 0,
            answering: false,
            ending: false,
        }
    }

    /// Starts a block of `frames`: forgets the last block's events and keeps
    /// what is sounding. The host calls it before each block.
    pub fn start(&mut self, frames: usize) {
        self.events.clear();
        self.frames = u32::try_from(frames).unwrap_or(u32::MAX).max(1);
        self.base = 0;
        self.last = 0;
        self.answering = false;
        if std::mem::take(&mut self.ending) {
            self.release_all(0);
        }
    }

    /// Ends every sounding note at the start of the next block: for a host
    /// resetting the plugin between blocks.
    pub fn reset(&mut self) {
        self.ending = true;
    }

    /// Starts a note at `frame`, `velocity` 0..1 (0 ends the note, as in
    /// MIDI). False when the block is full or there is no such note.
    pub fn note_on(&mut self, frame: u32, pitch: u8, velocity: f32, channel: u8) -> bool {
        if pitch > 127 || channel > 15 || velocity.is_nan() {
            return false;
        }
        if velocity <= 0.0 {
            self.note_off(frame, pitch, channel);
            return true;
        }
        // This note-on, its note-off, and one for each note sounding.
        if self.events.len() + self.count + 2 > self.capacity {
            return false;
        }
        self.note_off(frame, pitch, channel);
        let frame = self.place(frame);
        self.events.push(Event::NoteOn {
            frame,
            pitch,
            velocity: velocity.min(1.0),
            channel,
        });
        let (row, bit) = (usize::from(channel), 1u128 << pitch);
        self.sounding[row] |= bit;
        if !self.answering {
            self.own[row] |= bit;
        }
        self.count += 1;
        true
    }

    /// Ends a note at `frame`. Nothing happens when it is not sounding.
    pub fn note_off(&mut self, frame: u32, pitch: u8, channel: u8) {
        if !self.is_sounding(pitch, channel) {
            return;
        }
        let (row, bit) = (usize::from(channel), 1u128 << pitch);
        self.sounding[row] &= !bit;
        self.own[row] &= !bit;
        self.count -= 1;
        let frame = self.place(frame);
        // `note_on` kept room for it.
        self.events.push(Event::NoteOff {
            frame,
            pitch,
            channel,
        });
    }

    /// Sends any event at its own frame: a note, a controller, pitch bend or
    /// pressure. [`Event::AllNotesOff`] ends everything sounding. False when
    /// it was not taken: the block is full, or it is an [`Event::Param`],
    /// which hosts do not take from here.
    pub fn send(&mut self, event: Event) -> bool {
        match event {
            Event::NoteOn {
                frame,
                pitch,
                velocity,
                channel,
            } => self.note_on(frame, pitch, velocity, channel),
            Event::NoteOff {
                frame,
                pitch,
                channel,
            } => {
                self.note_off(frame, pitch, channel);
                true
            }
            Event::AllNotesOff { frame } => {
                self.release_all(frame);
                true
            }
            Event::Param { .. } => false,
            Event::Controller { frame, .. }
            | Event::PitchBend { frame, .. }
            | Event::Pressure { frame, .. } => {
                if self.events.len() + self.count + 1 > self.capacity {
                    return false;
                }
                let frame = self.place(frame);
                self.events.push(event.at(frame));
                true
            }
        }
    }

    /// Ends every sounding note at `frame`.
    pub fn release_all(&mut self, frame: u32) {
        self.release(frame, self.sounding);
    }

    /// Ends the notes the plugin made up: no key will let go of those.
    pub(crate) fn release_own(&mut self, frame: u32) {
        self.release(frame, self.own);
    }

    fn release(&mut self, frame: u32, notes: [u128; 16]) {
        for (channel, mut row) in (0u8..).zip(notes) {
            while row != 0 {
                self.note_off(frame, row.trailing_zeros() as u8, channel);
                row &= row - 1;
            }
        }
    }

    /// The note was started and has not ended.
    pub fn is_sounding(&self, pitch: u8, channel: u8) -> bool {
        pitch < 128
            && self
                .sounding
                .get(usize::from(channel))
                .is_some_and(|row| row >> pitch & 1 == 1)
    }

    /// What was sent since the block started, in frame order.
    pub fn events(&self) -> &[Event] {
        &self.events
    }

    /// Counts frames from `base` on, for a stretch of the block that starts
    /// there. While `answering`, notes sent belong to an incoming event.
    pub(crate) fn stretch(&mut self, base: usize, answering: bool) {
        self.base = u32::try_from(base).unwrap_or(u32::MAX);
        self.answering = answering;
    }

    /// `frame` as a frame of the block, in it and not before the last.
    fn place(&mut self, frame: u32) -> u32 {
        let frame = self.base.saturating_add(frame).min(self.frames - 1);
        self.last = self.last.max(frame);
        self.last
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_block_still_has_room_to_end_every_note() {
        let mut notes = NoteOutput::with_capacity(9);
        notes.start(64);
        let taken = (0..20)
            .filter(|&n| notes.note_on(0, 60 + n, 1.0, 0))
            .count();
        assert_eq!(taken, 4, "four on, four off, and one to spare");
        assert!(notes.send(Event::controller(0, 1, 0.5)));
        assert!(!notes.send(Event::controller(0, 1, 0.6)));
        notes.release_all(63);
        assert_eq!(notes.events().len(), 9);
        assert!((0..20).all(|n| !notes.is_sounding(60 + n, 0)));
    }

    #[test]
    fn a_note_played_again_ends_first() {
        let mut notes = NoteOutput::with_capacity(16);
        notes.start(64);
        notes.note_on(0, 60, 1.0, 0);
        notes.note_on(8, 60, 0.5, 0);
        assert_eq!(
            notes.events(),
            [
                Event::note_on(0, 60, 1.0),
                Event::note_off(8, 60),
                Event::note_on(8, 60, 0.5)
            ]
        );
        notes.note_on(9, 60, 0.0, 0);
        assert!(!notes.is_sounding(60, 0));
    }

    #[test]
    fn frames_stay_in_the_block_and_in_order() {
        let mut notes = NoteOutput::with_capacity(16);
        notes.start(64);
        notes.note_on(20, 60, 1.0, 0);
        notes.note_off(5, 60, 0); // would end before it starts
        notes.note_on(500, 62, 1.0, 0);
        let frames: Vec<u32> = notes.events().iter().map(Event::frame).collect();
        assert_eq!(frames, [20, 20, 63]);
    }

    #[test]
    fn a_reset_ends_notes_when_the_next_block_starts() {
        let mut notes = NoteOutput::with_capacity(16);
        notes.start(64);
        notes.note_on(0, 60, 1.0, 3);
        notes.reset();
        notes.start(64);
        assert_eq!(
            notes.events(),
            [Event::NoteOff {
                frame: 0,
                pitch: 60,
                channel: 3
            }]
        );
        notes.start(64);
        assert!(notes.events().is_empty());
    }

    #[test]
    fn what_makes_no_sense_is_refused() {
        let mut notes = NoteOutput::with_capacity(16);
        notes.start(0);
        assert!(!notes.note_on(0, 128, 1.0, 0));
        assert!(!notes.note_on(0, 60, 1.0, 16));
        assert!(!notes.note_on(0, 60, f32::NAN, 0));
        assert!(!notes.send(Event::param(0, 0, 1.0)));
        notes.note_off(0, 200, 99);
        assert!(notes.events().is_empty());
        assert!(!NoteOutput::default().note_on(0, 60, 1.0, 0), "no room");
    }
}
