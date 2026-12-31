//! The parts a [`NoteEffect`](super::NoteEffect) is made of: which keys are
//! down, when the next step is, and how long a note lasts.

use crate::plugin::note_output::NoteOutput;
use crate::plugin::param::Params;
use crate::plugin::voice::{Event, Note};

/// Most keys [`HeldNotes`] remembers.
const KEYS: usize = 128;

/// The keys that are down, in the order they were played and from low to
/// high. Never allocates.
///
/// ```
/// use superb::plugin::{Event, HeldNotes};
///
/// let mut held = HeldNotes::default();
/// for pitch in [67, 60, 64] {
///     held.hear(&Event::note_on(0, pitch, 0.8));
/// }
/// assert_eq!(held.played().iter().map(|n| n.pitch).collect::<Vec<_>>(), [67, 60, 64]);
/// assert_eq!(held.sorted().iter().map(|n| n.pitch).collect::<Vec<_>>(), [60, 64, 67]);
/// held.hear(&Event::note_off(0, 60));
/// assert_eq!(held.len(), 2);
/// ```
#[derive(Clone, Debug)]
pub struct HeldNotes {
    played: [Note; KEYS],
    sorted: [Note; KEYS],
    len: usize,
}

impl Default for HeldNotes {
    fn default() -> Self {
        let none = Note::new(0, 0.0, 0);
        Self {
            played: [none; KEYS],
            sorted: [none; KEYS],
            len: 0,
        }
    }
}

impl HeldNotes {
    /// Follows a note-on, a note-off or "all notes off", and says whether
    /// `event` was one. Anything else changes nothing: pass it on. A key
    /// played again moves to the end; past 128 keys, new ones are ignored.
    pub fn hear(&mut self, event: &Event) -> bool {
        match *event {
            Event::NoteOn {
                pitch,
                velocity,
                channel,
                ..
            } => {
                self.remove(pitch, channel);
                if velocity > 0.0 && self.len < KEYS {
                    let note = Note::new(pitch, velocity, channel);
                    let key = |n: &Note| (n.pitch, n.channel);
                    let at = self.sorted().partition_point(|n| key(n) < key(&note));
                    self.sorted.copy_within(at..self.len, at + 1);
                    self.sorted[at] = note;
                    self.played[self.len] = note;
                    self.len += 1;
                }
            }
            Event::NoteOff { pitch, channel, .. } => self.remove(pitch, channel),
            Event::AllNotesOff { .. } => self.clear(),
            _ => return false,
        }
        true
    }

    fn remove(&mut self, pitch: u8, channel: u8) {
        let same = |n: &Note| n.pitch == pitch && n.channel == channel;
        let (Some(a), Some(b)) = (
            self.played().iter().position(same),
            self.sorted().iter().position(same),
        ) else {
            return;
        };
        self.played.copy_within(a + 1..self.len, a);
        self.sorted.copy_within(b + 1..self.len, b);
        self.len -= 1;
    }

    /// Forgets every key.
    pub fn clear(&mut self) {
        self.len = 0;
    }

    /// The keys in the order they were played.
    pub fn played(&self) -> &[Note] {
        &self.played[..self.len]
    }

    /// The keys from low to high.
    pub fn sorted(&self) -> &[Note] {
        &self.sorted[..self.len]
    }

    /// How many keys are down.
    pub fn len(&self) -> usize {
        self.len
    }

    /// No key is down.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

/// How far the host's position may drift from where the last block ended,
/// in quarter notes, before it counts as a jump: a tempo ramp moves it a
/// little, a seek or a loop a lot.
const DRIFT: f64 = 0.05;

/// A clock that ticks in time with the host.
///
/// While the host plays, its steps are the song's own grid: sixteenths fall
/// on the sixteenths, wherever playback started, and through tempo changes,
/// seeks and loops, with no step missed or played twice between blocks.
/// While the host is stopped it runs on by itself at the host's tempo, so
/// keys still play; [`restart`](Self::restart) it when the first one goes
/// down. For silence while stopped, look at `p.transport.playing`.
///
/// ```
/// use superb::plugin::{Param, Params, StepClock, Transport};
///
/// let mut p = Params::new(&[], 48_000.0);
/// // Half a beat before beat 1, at 120 BPM: 12 000 frames to go.
/// p.transport = Transport { playing: true, beat: 0.5, ..Transport::default() };
/// let mut clock = StepClock::default();
/// let steps: Vec<_> = clock.steps(1.0, 24_000, &p).collect();
/// assert_eq!(steps.len(), 1);
/// assert_eq!((steps[0].frame, steps[0].frames, steps[0].index), (12_000, 24_000.0, 1));
/// ```
#[derive(Clone, Debug, Default)]
pub struct StepClock {
    /// Where the clock is when it runs by itself, in quarter notes.
    free: f64,
    /// Steps before this beat have been given out.
    done: Option<f64>,
    playing: bool,
}

/// One tick of a [`StepClock`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    /// The frame it falls on, from the start of the stretch.
    pub frame: u32,
    /// How long the step is, in frames.
    pub frames: f32,
    /// Which step it is: steps since the song's start while the host plays,
    /// since the last restart otherwise.
    pub index: i64,
}

impl StepClock {
    /// The steps, each `beats` quarter notes long (0.25 is a sixteenth),
    /// that fall in the next `frames`. Call it once for every stretch
    /// [`NoteEffect::process`](super::NoteEffect::process) runs.
    pub fn steps(&mut self, beats: f64, frames: usize, p: &Params) -> Steps {
        let now = &p.transport;
        let per_frame = now.beats_per_frame(p.rate);
        // Never more than a step a frame.
        let step = beats.max(per_frame).min(1.0e6);
        let mut out = Steps {
            spans: [Span::default(); 2],
            step,
            per_frame,
            last: frames.saturating_sub(1) as f64,
            index: None,
            at: 0,
        };
        if frames == 0 {
            return out;
        }
        if now.playing != self.playing {
            self.playing = now.playing;
            self.free = 0.0;
            self.done = None;
        }
        let beat = if now.playing { now.beat } else { self.free };
        let end = beat + frames as f64 * per_frame;
        // A step belongs to the frame nearest it, so a stretch covers from
        // half a frame before its first to half a frame before its end.
        let half = per_frame * 0.5;
        let from = match self.done {
            Some(done) if (done - (beat - half)).abs() < DRIFT => done,
            _ => beat - half,
        };
        let done = match now.loop_end_within(beat, end) {
            Some(loop_end) => {
                out.spans[0] = Span {
                    from,
                    to: loop_end - half,
                    origin: beat,
                };
                // The loop's start plays right after its end.
                out.spans[1] = Span {
                    from: now.loop_start - half,
                    to: now.loop_start + (end - loop_end) - half,
                    origin: now.loop_start - (loop_end - beat),
                };
                out.spans[1].to
            }
            None => {
                let to = (end - half).max(from);
                out.spans[0] = Span {
                    from,
                    to,
                    origin: beat,
                };
                to
            }
        };
        self.done = Some(done);
        if !now.playing {
            self.free = end;
        }
        out
    }

    /// While the host is stopped, makes the next step fall at once: for the
    /// first key of a chord. While it plays, the song's grid decides and
    /// nothing changes.
    pub fn restart(&mut self) {
        if !self.playing {
            self.free = 0.0;
            self.done = None;
        }
    }
}

/// A run of beats without a jump.
#[derive(Clone, Copy, Debug, Default)]
struct Span {
    from: f64,
    to: f64,
    /// The beat frame 0 would be on.
    origin: f64,
}

/// The [`Step`]s of one stretch, in order: what [`StepClock::steps`] gives.
#[derive(Clone, Debug)]
pub struct Steps {
    spans: [Span; 2],
    step: f64,
    per_frame: f64,
    last: f64,
    index: Option<f64>,
    at: usize,
}

impl Iterator for Steps {
    type Item = Step;

    fn next(&mut self) -> Option<Step> {
        while let Some(span) = self.spans.get(self.at) {
            let mut index = match self.index {
                Some(last) => last + 1.0,
                None => (span.from / self.step).floor(),
            };
            // The same comparison ends one stretch and starts the next, so
            // rounding cannot drop a step between them.
            while index * self.step < span.from {
                index += 1.0;
            }
            if index * self.step < span.to {
                self.index = Some(index);
                let frame = (index * self.step - span.origin) / self.per_frame;
                return Some(Step {
                    frame: frame.round().clamp(0.0, self.last) as u32,
                    frames: (self.step / self.per_frame) as f32,
                    index: index as i64,
                });
            }
            self.index = None;
            self.at += 1;
        }
        None
    }
}

/// Most notes a [`NoteGate`] times at once.
const TIMED: usize = 32;

#[derive(Clone, Copy, Debug)]
struct Timed {
    pitch: u8,
    channel: u8,
    /// Frames until it ends.
    left: u32,
}

/// Plays notes for a set length and ends each one on time, however many
/// blocks later that is. Never allocates.
///
/// [`play`](Self::play) the notes of a stretch in order, then
/// [`run`](Self::run) it once over the same frames.
///
/// A note is also ended when the host stops, resets or bypasses the plugin:
/// the [`NoteOutput`] sees to that, with nothing to write here.
///
/// ```
/// use superb::plugin::{Event, Note, NoteGate, NoteOutput};
///
/// let mut out = NoteOutput::with_capacity(64);
/// let mut gate = NoteGate::default();
/// out.start(100);
/// gate.play(90, Note::new(60, 1.0, 0), 20.0, &mut out);
/// gate.run(100, &mut out);
/// assert_eq!(out.events(), [Event::note_on(90, 60, 1.0)]);
/// out.start(100);
/// gate.run(100, &mut out);
/// assert_eq!(out.events(), [Event::note_off(10, 60)]);
/// ```
#[derive(Clone, Debug, Default)]
pub struct NoteGate {
    notes: [Option<Timed>; TIMED],
}

impl NoteGate {
    /// Plays `note` at `frame` for `length` frames (at least one). A note
    /// still sounding at the same pitch ends first; a 33rd at once ends the
    /// one that had the least left. False when the block has no room for
    /// it.
    pub fn play(&mut self, frame: u32, note: Note, length: f32, out: &mut NoteOutput) -> bool {
        self.end_until(frame, out);
        let same = |n: &Option<Timed>| {
            n.is_some_and(|n| n.pitch == note.pitch && n.channel == note.channel)
        };
        let slot = self
            .notes
            .iter()
            .position(same)
            .or_else(|| self.notes.iter().position(Option::is_none))
            .or_else(|| self.soonest())
            .unwrap_or(0);
        if !out.note_on(frame, note.pitch, note.velocity, note.channel) {
            return false;
        }
        let timed = Timed {
            pitch: note.pitch,
            channel: note.channel,
            left: frame.saturating_add(length.round().max(1.0) as u32),
        };
        if let Some(old) = self.notes[slot].replace(timed) {
            if (old.pitch, old.channel) != (note.pitch, note.channel) {
                out.note_off(frame, old.pitch, old.channel);
            }
        }
        true
    }

    /// Ends the notes whose time is up in the next `frames`, and counts the
    /// rest down. Call it once for every stretch, after its notes are
    /// played.
    pub fn run(&mut self, frames: usize, out: &mut NoteOutput) {
        let frames = u32::try_from(frames).unwrap_or(u32::MAX);
        if let Some(last) = frames.checked_sub(1) {
            self.end_until(last, out);
        }
        for note in self.notes.iter_mut().flatten() {
            note.left -= frames;
        }
    }

    /// Ends every note at `frame`.
    pub fn release(&mut self, frame: u32, out: &mut NoteOutput) {
        for note in self.notes.iter_mut().filter_map(Option::take) {
            out.note_off(frame, note.pitch, note.channel);
        }
    }

    /// Ends the notes due at `frame` or before, soonest first.
    fn end_until(&mut self, frame: u32, out: &mut NoteOutput) {
        while let Some(slot) = self.soonest() {
            let Some(note) = self.notes[slot].filter(|n| n.left <= frame) else {
                return;
            };
            out.note_off(note.left, note.pitch, note.channel);
            self.notes[slot] = None;
        }
    }

    /// The note with the least left.
    fn soonest(&self) -> Option<usize> {
        let left = |slot: &usize| self.notes[*slot].map(|n| n.left);
        (0..TIMED).filter(|i| left(i).is_some()).min_by_key(left)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::Transport;

    fn params(rate: f32, now: Transport) -> Params {
        let mut p = Params::new(&[], rate);
        p.transport = now;
        p
    }

    /// The absolute frame and index of every step over `blocks`, the host
    /// reporting its position each time.
    fn walk(
        clock: &mut StepClock,
        beats: f64,
        rate: f32,
        mut now: Transport,
        blocks: &[usize],
        wobble: impl Fn(usize) -> f64,
    ) -> Vec<(usize, i64)> {
        let (mut at, mut out) = (0, Vec::new());
        for (i, &frames) in blocks.iter().enumerate() {
            let mut said = now;
            said.beat += wobble(i);
            let p = params(rate, said);
            out.extend(
                clock
                    .steps(beats, frames, &p)
                    .map(|s| (at + s.frame as usize, s.index)),
            );
            now = now.after(frames, rate);
            at += frames;
        }
        out
    }

    #[test]
    fn no_step_is_missed_or_doubled_between_blocks() {
        // A sixteenth at 120 BPM and 44.1 kHz is 5512.5 frames: every other
        // step falls between two frames, where rounding could go either way.
        for size in [1, 7, 64, 441, 5_512, 5_513, 11_025] {
            for error in [0.0, 1e-9, 1e-4] {
                let mut clock = StepClock::default();
                let now = Transport {
                    playing: true,
                    ..Transport::default()
                };
                let blocks = vec![size; 60_000 / size + 1];
                let steps = walk(&mut clock, 0.25, 44_100.0, now, &blocks, |i| {
                    // Playback starts on the beat; what follows wobbles.
                    match i {
                        0 => 0.0,
                        i if i % 2 == 0 => error,
                        _ => -error,
                    }
                });
                let indices: Vec<i64> = steps.iter().map(|s| s.1).collect();
                let expected: Vec<i64> = (0..indices.len() as i64).collect();
                assert_eq!(indices, expected, "blocks of {size}, off by {error}");
                assert!(indices.len() >= 10);
                for (frame, index) in steps {
                    let exact = index as f64 * 5_512.5;
                    let off = (frame as f64 - exact).abs();
                    assert!(off <= 1.0 + error * 22_050.0, "{index} at {frame}");
                }
            }
        }
    }

    #[test]
    fn it_follows_a_seek_and_a_loop_that_wraps_inside_a_block() {
        // A beat is 100 frames. The loop is beats 1 to 2.
        let now = Transport {
            playing: true,
            tempo: 60.0,
            beat: 1.5,
            looping: true,
            loop_start: 1.0,
            loop_end: 2.0,
            ..Transport::default()
        };
        let mut clock = StepClock::default();
        let steps = walk(&mut clock, 0.5, 100.0, now, &[120, 120], |_| 0.0);
        assert_eq!(
            steps,
            [(0, 3), (50, 2), (100, 3), (150, 2), (200, 3)],
            "beat 1.5, then the loop's start in place of beat 2"
        );
        let seek = Transport {
            beat: 7.9,
            looping: false,
            ..now
        };
        let steps = walk(&mut clock, 0.5, 100.0, seek, &[20], |_| 0.0);
        assert_eq!(steps, [(10, 16)]);
    }

    #[test]
    fn stopped_it_runs_by_itself_from_the_restart() {
        let now = Transport {
            tempo: 60.0,
            ..Transport::default()
        };
        let mut clock = StepClock::default();
        let steps = walk(&mut clock, 0.5, 100.0, now, &[70, 10], |_| 0.0);
        assert_eq!(steps, [(0, 0), (50, 1)]);
        clock.restart();
        let steps = walk(&mut clock, 0.5, 100.0, now, &[60], |_| 0.0);
        assert_eq!(steps, [(0, 0), (50, 1)]);
        // Playing again goes back to the song's grid.
        let playing = Transport {
            playing: true,
            beat: 3.25,
            ..now
        };
        let steps = walk(&mut clock, 0.5, 100.0, playing, &[60], |_| 0.0);
        assert_eq!(steps, [(25, 7)]);
    }

    #[test]
    fn nonsense_lengths_do_not_hang_the_clock() {
        let p = params(100.0, Transport::default());
        for beats in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(StepClock::default().steps(beats, 64, &p).count() <= 64);
        }
        assert_eq!(StepClock::default().steps(1.0, 0, &p).count(), 0);
    }

    #[test]
    fn a_full_length_note_ends_before_the_next_begins() {
        let mut out = NoteOutput::with_capacity(64);
        let mut gate = NoteGate::default();
        out.start(100);
        for (i, pitch) in (0u32..).zip([60, 64, 60]) {
            gate.play(i * 30, Note::new(pitch, 1.0, 0), 30.0, &mut out);
        }
        gate.run(100, &mut out);
        assert_eq!(
            out.events(),
            [
                Event::note_on(0, 60, 1.0),
                Event::note_off(30, 60),
                Event::note_on(30, 64, 1.0),
                Event::note_off(60, 64),
                Event::note_on(60, 60, 1.0),
                Event::note_off(90, 60),
            ]
        );
    }

    #[test]
    fn a_crowded_gate_still_ends_every_note() {
        let mut out = NoteOutput::with_capacity(512);
        let mut gate = NoteGate::default();
        out.start(100);
        for i in 0..40u8 {
            assert!(gate.play(0, Note::new(i, 1.0, 0), 50.0 + f32::from(i), &mut out));
        }
        assert!(!out.is_sounding(0, 0) && out.is_sounding(39, 0));
        gate.run(100, &mut out);
        assert_eq!(out.events().len(), 80);
        assert!((0..40).all(|i| !out.is_sounding(i, 0)));
        gate.play(0, Note::new(60, 1.0, 0), 1e9, &mut out);
        gate.release(5, &mut out);
        assert!(!out.is_sounding(60, 0));
    }

    #[test]
    fn held_notes_survive_a_flood_and_a_repeat() {
        let mut held = HeldNotes::default();
        for channel in 0..2 {
            for pitch in (0..128).rev() {
                assert!(held.hear(&Event::NoteOn {
                    frame: 0,
                    pitch,
                    velocity: 1.0,
                    channel
                }));
            }
        }
        assert_eq!(held.len(), 128);
        assert!(held.sorted().windows(2).all(|w| w[0].pitch < w[1].pitch));
        held.hear(&Event::note_on(0, 127, 0.5));
        assert_eq!(held.played()[127].pitch, 127);
        assert_eq!(held.played()[127].velocity, 0.5);
        assert!(!held.hear(&Event::controller(0, 1, 1.0)));
        held.hear(&Event::AllNotesOff { frame: 0 });
        assert!(held.is_empty());
    }
}
