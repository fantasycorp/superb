//! Voices, polyphony, and the trait a host drives.

use crate::dsp::param::{check, Param, Params};
use crate::primitives::Result;

/// What kind of plugin this is; hosts file it accordingly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Makes sound from notes.
    Instrument,
    /// Changes sound passing through.
    Effect,
}

/// Static facts about a plugin.
///
/// `id` is reverse-DNS and stable forever: saved sessions, and the VST3 class
/// id derived from it, key on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Info {
    /// The name hosts show.
    pub name: &'static str,
    /// Stable identity, reverse-DNS (`dev.superb.sub`).
    pub id: &'static str,
    /// Who made it.
    pub vendor: &'static str,
    /// Version, as hosts show it.
    pub version: &'static str,
    /// Instrument or effect.
    pub kind: Kind,
}

impl Info {
    /// An instrument called `name` with the stable `id`.
    pub const fn instrument(name: &'static str, id: &'static str) -> Self {
        Self {
            name,
            id,
            vendor: "Superb",
            version: "0.1.0",
            kind: Kind::Instrument,
        }
    }

    /// An effect called `name` with the stable `id`.
    pub const fn effect(name: &'static str, id: &'static str) -> Self {
        Self::instrument(name, id).kind(Kind::Effect)
    }

    /// The same, of another kind.
    pub const fn kind(mut self, kind: Kind) -> Self {
        self.kind = kind;
        self
    }

    /// An instrument named after the Rust type `T` (`Sub` for `my_synth::Sub`),
    /// with the full type path as its id. What [`Voice::info`] gives when a
    /// voice does not say; a plugin you ship should name its own stable id,
    /// because the compiler does not promise type names stay the same.
    pub fn of<T: ?Sized>() -> Self {
        let path = core::any::type_name::<T>();
        let bare = path.split('<').next().unwrap_or(path);
        let name = bare.rsplit("::").next().unwrap_or(bare);
        Self::instrument(name, path)
    }

    /// The same, with another vendor.
    pub const fn vendor(mut self, vendor: &'static str) -> Self {
        self.vendor = vendor;
        self
    }

    /// The same, with another version.
    pub const fn version(mut self, version: &'static str) -> Self {
        self.version = version;
        self
    }
}

/// A note as a voice sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Note {
    /// MIDI note number, 0..=127 (60 is middle C).
    pub pitch: u8,
    /// Its frequency in Hz (A4, note 69, is 440 Hz).
    pub hz: f32,
    /// How hard it was struck, 0..1.
    pub velocity: f32,
    /// MIDI channel, 0..=15.
    pub channel: u8,
    /// True until the note is let go; a voice keeps sounding after that
    /// until it returns `None`.
    pub held: bool,
}

impl Note {
    /// A held note.
    pub fn new(pitch: u8, velocity: f32, channel: u8) -> Self {
        Self {
            pitch,
            hz: 440.0 * 2f32.powf((f32::from(pitch) - 69.0) / 12.0),
            velocity: velocity.clamp(0.0, 1.0),
            channel,
            held: true,
        }
    }
}

/// One note of an instrument, sample by sample. Write this; [`Poly`] does
/// the rest.
///
/// A new voice starts as `Default::default()` for each note, so a voice
/// needs no "note on" code: its envelope opens because `note.held` is true.
pub trait Voice: Default + Send + 'static {
    /// The parameters, read back in this order with `p.values()`. None by
    /// default.
    const PARAMS: &'static [Param] = &[];

    /// Name, stable id, vendor. By default named after the type
    /// ([`Info::of`]).
    fn info() -> Info {
        Info::of::<Self>()
    }

    /// The next sample of this note, or `None` when the voice has finished
    /// (typically when its envelope has released), which frees it.
    fn next(&mut self, note: &Note, p: &Params) -> Option<f32>;
}

/// Something a host sends a processor, stamped with the frame in the block
/// where it happens. A block's events are in frame order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    /// A note starts.
    NoteOn {
        /// Frame in the block.
        frame: u32,
        /// MIDI note number.
        pitch: u8,
        /// 0..1.
        velocity: f32,
        /// MIDI channel.
        channel: u8,
    },
    /// A note is let go.
    NoteOff {
        /// Frame in the block.
        frame: u32,
        /// MIDI note number.
        pitch: u8,
        /// MIDI channel.
        channel: u8,
    },
    /// Every note is let go (a stop, a panic).
    AllNotesOff {
        /// Frame in the block.
        frame: u32,
    },
    /// A parameter changes, in plain units.
    Param {
        /// Frame in the block.
        frame: u32,
        /// The parameter's id.
        id: u32,
        /// The new plain value (clamped by the receiver).
        value: f32,
    },
}

impl Event {
    /// A note-on on channel 0.
    pub fn note_on(frame: u32, pitch: u8, velocity: f32) -> Self {
        Event::NoteOn {
            frame,
            pitch,
            velocity,
            channel: 0,
        }
    }

    /// A note-off on channel 0.
    pub fn note_off(frame: u32, pitch: u8) -> Self {
        Event::NoteOff {
            frame,
            pitch,
            channel: 0,
        }
    }

    /// Parameter number `id` (its position in the list) changes to `value`.
    pub fn param(frame: u32, id: u32, value: f32) -> Self {
        Event::Param { frame, id, value }
    }

    /// Where in the block it happens.
    pub fn frame(&self) -> u32 {
        match *self {
            Event::NoteOn { frame, .. }
            | Event::NoteOff { frame, .. }
            | Event::AllNotesOff { frame }
            | Event::Param { frame, .. } => frame,
        }
    }
}

/// What a host drives, block by block: a plugin as an object. [`Poly`]
/// implements it for any [`Voice`]; a host (a Superb track, a VST3 wrapper)
/// only ever sees this.
pub trait Processor: Send {
    /// Name, id and kind.
    fn info(&self) -> Info;
    /// The parameters.
    fn params(&self) -> &'static [Param];
    /// Prepares for a sample rate and a largest block. May allocate.
    fn activate(&mut self, rate: f32, max_frames: usize) -> Result<()>;
    /// Silences everything (voices, filters) without allocating.
    fn reset(&mut self);
    /// The current plain value of parameter `id`.
    fn param(&self, id: u32) -> Option<f32>;
    /// Sets parameter `id` now, outside a block (clamped). False for an
    /// unknown id.
    fn set_param(&mut self, id: u32, value: f32) -> bool;
    /// Renders `outputs[0].len()` frames into every output plane
    /// (overwriting them), applying `events` at their frames. Never
    /// allocates, locks or blocks.
    fn process(&mut self, outputs: &mut [&mut [f32]], events: &[Event]);

    /// How many frames late the output is (a lookahead); hosts delay
    /// everything else to match. None by default.
    fn latency(&self) -> u32 {
        0
    }
}

struct Slot<V> {
    voice: V,
    note: Note,
    /// Order of the note-on, for stealing the oldest.
    age: u64,
}

/// `N` voices of `V` at once: note allocation, stealing, parameter changes
/// at their frames, and a mono sum written to every output channel at
/// -6 dB, so a few loud voices do not clip.
pub struct Poly<V: Voice, const N: usize> {
    slots: [Option<Slot<V>>; N],
    params: Params,
    counter: u64,
}

impl<V: Voice, const N: usize> Default for Poly<V, N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<V: Voice, const N: usize> Poly<V, N> {
    /// A silent instrument with every parameter at its default, at 48 kHz
    /// until [`Processor::activate`].
    pub fn new() -> Self {
        Self {
            slots: core::array::from_fn(|_| None),
            params: Params::new(V::PARAMS, 48_000.0),
            counter: 0,
        }
    }

    /// How many voices are sounding.
    pub fn voices(&self) -> usize {
        self.slots.iter().filter(|s| s.is_some()).count()
    }

    /// The parameter values the voices see.
    pub fn values(&self) -> &Params {
        &self.params
    }

    fn apply(&mut self, event: &Event) {
        match *event {
            Event::NoteOn {
                pitch,
                velocity,
                channel,
                ..
            } => {
                if velocity <= 0.0 {
                    return self.release(pitch, channel);
                }
                self.counter += 1;
                let index = match self.slots.iter().position(|s| s.is_none()) {
                    Some(free) => free,
                    None => self.oldest(),
                };
                self.slots[index] = Some(Slot {
                    voice: V::default(),
                    note: Note::new(pitch, velocity, channel),
                    age: self.counter,
                });
            }
            Event::NoteOff { pitch, channel, .. } => self.release(pitch, channel),
            Event::AllNotesOff { .. } => {
                for slot in self.slots.iter_mut().flatten() {
                    slot.note.held = false;
                }
            }
            Event::Param { id, value, .. } => {
                if let Some(spec) = V::PARAMS.get(id as usize) {
                    self.params.set(id, spec.clamp(value));
                }
            }
        }
    }

    /// The slot to steal: the oldest released note, else the oldest note.
    fn oldest(&self) -> usize {
        let mut best = 0;
        let mut best_key = (true, u64::MAX);
        for (i, slot) in self.slots.iter().enumerate() {
            if let Some(s) = slot {
                let key = (s.note.held, s.age);
                if key < best_key {
                    best_key = key;
                    best = i;
                }
            }
        }
        best
    }

    fn release(&mut self, pitch: u8, channel: u8) {
        for slot in self.slots.iter_mut().flatten() {
            if slot.note.pitch == pitch && slot.note.channel == channel {
                slot.note.held = false;
            }
        }
    }
}

impl<V: Voice, const N: usize> Processor for Poly<V, N> {
    fn info(&self) -> Info {
        V::info()
    }

    fn params(&self) -> &'static [Param] {
        V::PARAMS
    }

    fn activate(&mut self, rate: f32, _max_frames: usize) -> Result<()> {
        check(V::PARAMS)?;
        if rate.is_nan() || rate <= 0.0 {
            return Err(crate::primitives::SuperbError::InvalidArgument {
                what: "the sample rate must be above 0",
            });
        }
        self.params.rate = rate;
        self.reset();
        Ok(())
    }

    fn reset(&mut self) {
        for slot in self.slots.iter_mut() {
            *slot = None;
        }
    }

    fn param(&self, id: u32) -> Option<f32> {
        self.params.get(id)
    }

    fn set_param(&mut self, id: u32, value: f32) -> bool {
        match V::PARAMS.get(id as usize) {
            Some(spec) => self.params.set(id, spec.clamp(value)),
            None => false,
        }
    }

    fn process(&mut self, outputs: &mut [&mut [f32]], events: &[Event]) {
        let frames = outputs.first().map_or(0, |o| o.len());
        let mut next_event = 0;
        for frame in 0..frames {
            while let Some(event) = events.get(next_event) {
                if event.frame() as usize > frame {
                    break;
                }
                self.apply(event);
                next_event += 1;
            }
            let mut sum = 0.0;
            for slot in self.slots.iter_mut() {
                if let Some(s) = slot {
                    match s.voice.next(&s.note, &self.params) {
                        Some(sample) => sum += sample,
                        None => *slot = None,
                    }
                }
            }
            let out = sum * 0.5;
            for plane in outputs.iter_mut() {
                if let Some(x) = plane.get_mut(frame) {
                    *x = out;
                }
            }
        }
        // Events past the block's end land at its last frame.
        for event in events.get(next_event..).unwrap_or(&[]) {
            self.apply(event);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::Adsr;
    use crate::primitives::realtime::assert_no_alloc;

    /// A voice that plays its level until let go, then stops at once.
    #[derive(Default)]
    struct Dc {
        amp: Adsr,
    }

    impl Voice for Dc {
        const PARAMS: &'static [Param] = &[Param::new("Level", 0.0, 1.0, 1.0)];
        fn next(&mut self, note: &Note, p: &Params) -> Option<f32> {
            Some(self.amp.next(note.held, 0.0, 0.0, 1.0, 0.0, p.rate)? * p[0])
        }
    }

    fn render(poly: &mut Poly<Dc, 2>, frames: usize, events: &[Event]) -> Vec<f32> {
        let mut out = vec![0.0; frames];
        poly.process(&mut [&mut out[..]], events);
        out
    }

    #[test]
    fn notes_start_and_stop_on_their_frames() {
        let mut poly = Poly::<Dc, 2>::new();
        poly.activate(48_000.0, 64).unwrap();
        let out = render(
            &mut poly,
            8,
            &[Event::note_on(2, 60, 1.0), Event::note_off(6, 60)],
        );
        assert_eq!(out, [0.0, 0.0, 0.5, 0.5, 0.5, 0.5, 0.0, 0.0]);
        assert_eq!(poly.voices(), 0);
    }

    #[test]
    fn parameters_change_on_their_frame_and_are_clamped() {
        let mut poly = Poly::<Dc, 2>::new();
        poly.activate(48_000.0, 64).unwrap();
        let out = render(
            &mut poly,
            4,
            &[Event::note_on(0, 60, 1.0), Event::param(2, 0, 0.5)],
        );
        assert_eq!(out, [0.5, 0.5, 0.25, 0.25]);
        assert!(poly.set_param(0, 7.0));
        assert_eq!(poly.param(0), Some(1.0));
        assert!(!poly.set_param(1, 0.0));
    }

    #[test]
    fn a_third_note_steals_the_oldest_voice() {
        let mut poly = Poly::<Dc, 2>::new();
        poly.activate(48_000.0, 64).unwrap();
        let on = [
            Event::note_on(0, 60, 1.0),
            Event::note_on(0, 62, 1.0),
            Event::note_on(1, 64, 1.0),
        ];
        render(&mut poly, 2, &on);
        assert_eq!(poly.voices(), 2);
        // 60 was stolen: letting it go changes nothing, 62 and 64 still sound.
        let out = render(&mut poly, 1, &[Event::note_off(0, 60)]);
        assert_eq!(out, [1.0]);
    }

    #[test]
    fn processing_never_allocates() {
        let mut poly = crate::dsp::Subtractive::new();
        poly.activate(48_000.0, 256).unwrap();
        let mut left = vec![0.0; 256];
        let mut right = vec![0.0; 256];
        let events = [
            Event::note_on(0, 48, 0.9),
            Event::note_on(10, 55, 0.9),
            Event::Param {
                frame: 20,
                id: 0,
                value: 400.0,
            },
            Event::AllNotesOff { frame: 200 },
        ];
        assert_no_alloc(|| {
            for _ in 0..8 {
                poly.process(&mut [&mut left[..], &mut right[..]], &events);
            }
        });
        assert!(left.iter().all(|s| s.is_finite()));
    }

    #[test]
    fn bad_parameter_lists_are_refused_at_activate() {
        #[derive(Default)]
        struct Bad;
        impl Voice for Bad {
            const PARAMS: &'static [Param] = &[Param::new("x", 0.0, 1.0, 2.0)];
            fn next(&mut self, _: &Note, _: &Params) -> Option<f32> {
                None
            }
        }
        assert!(Poly::<Bad, 1>::new().activate(48_000.0, 64).is_err());
        assert!(Poly::<Dc, 1>::new().activate(0.0, 64).is_err());
    }
}
