//! Voices, polyphony, and the trait a host drives.

use crate::dsp::note_output::NoteOutput;
use crate::dsp::param::{check, Param, Params, Preset, Transport};
use crate::primitives::Result;

/// What kind of plugin this is; hosts file it accordingly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Makes sound from notes.
    Instrument,
    /// Changes sound passing through.
    Effect,
    /// Turns notes into other notes, before an instrument plays them.
    NoteEffect,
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
    /// Instrument, effect or note effect.
    pub kind: Kind,
    /// Audio Unit manufacturer code: four characters, at least one of them
    /// upper case (Apple keeps all-lower-case codes). All zero means one
    /// derived from [`vendor`](Self::vendor). Register yours with Apple and
    /// set it with [`au`](Self::au) before shipping an Audio Unit.
    pub au_manufacturer: [u8; 4],
    /// Audio Unit subtype code: four characters, unique among your
    /// plugins. All zero means one derived from [`id`](Self::id).
    pub au_subtype: [u8; 4],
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
            au_manufacturer: [0; 4],
            au_subtype: [0; 4],
        }
    }

    /// An effect called `name` with the stable `id`.
    pub const fn effect(name: &'static str, id: &'static str) -> Self {
        Self::instrument(name, id).kind(Kind::Effect)
    }

    /// A note effect called `name` with the stable `id`.
    pub const fn note_effect(name: &'static str, id: &'static str) -> Self {
        Self::instrument(name, id).kind(Kind::NoteEffect)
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

    /// The same, with the Audio Unit `manufacturer` and `subtype` codes
    /// (`*b"Acme"`, `*b"Drv1"`). Logic and GarageBand know an Audio Unit by
    /// these, so they must never change once it ships.
    pub const fn au(mut self, manufacturer: [u8; 4], subtype: [u8; 4]) -> Self {
        self.au_manufacturer = manufacturer;
        self.au_subtype = subtype;
        self
    }
}

/// A note as a voice sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Note {
    /// MIDI note number, 0..=127 (60 is middle C).
    pub pitch: u8,
    /// Its frequency in Hz now, pitch bend included (A4, note 69, is 440 Hz
    /// unbent).
    pub hz: f32,
    /// How hard it was struck, 0..1.
    pub velocity: f32,
    /// MIDI channel, 0..=15.
    pub channel: u8,
    /// True until the note is let go (and, while the sustain pedal is down,
    /// until the pedal comes up); a voice keeps sounding after that until
    /// it returns `None`.
    pub held: bool,
    /// The channel's pitch bend now, in semitones.
    pub bend: f32,
    /// Aftertouch on this note (polyphonic pressure, or the channel's
    /// pressure when the controller sends no per-note value), 0..1.
    pub pressure: f32,
}

impl Note {
    /// A held note.
    pub fn new(pitch: u8, velocity: f32, channel: u8) -> Self {
        Self {
            pitch,
            hz: hz_of(f32::from(pitch)),
            velocity: velocity.clamp(0.0, 1.0),
            channel,
            held: true,
            bend: 0.0,
            pressure: 0.0,
        }
    }

    /// The same note bent by `semitones`.
    fn bent(mut self, semitones: f32) -> Self {
        self.bend = semitones;
        self.hz = hz_of(f32::from(self.pitch) + semitones);
        self
    }
}

fn hz_of(pitch: f32) -> f32 {
    440.0 * 2f32.powf((pitch - 69.0) / 12.0)
}

/// One note of an instrument, sample by sample. Write this; [`Poly`] does
/// the rest.
///
/// A new voice starts as `Default::default()` for each note, so a voice
/// needs no "note on" code: its envelope opens because `note.held` is true.
/// Write [`next`](Voice::next) for a mono voice, or
/// [`next_stereo`](Voice::next_stereo) for one that pans or spreads.
pub trait Voice: Default + Send + 'static {
    /// The parameters, read back in this order with `p.values()`. None by
    /// default.
    const PARAMS: &'static [Param] = &[];

    /// Presets the plugin ships with. None by default.
    const PRESETS: &'static [Preset] = &[];

    /// How far a full pitch bend moves a note, in semitones.
    const BEND_RANGE: f32 = 2.0;

    /// Name, stable id, vendor. By default named after the type
    /// ([`Info::of`]).
    fn info() -> Info {
        Info::of::<Self>()
    }

    /// The next sample of this note, or `None` when the voice has finished
    /// (typically when its envelope has released), which frees it. A voice
    /// that writes [`next_stereo`](Voice::next_stereo) instead leaves this
    /// alone.
    fn next(&mut self, note: &Note, p: &Params) -> Option<f32> {
        let _ = (note, p);
        None
    }

    /// The next `[left, right]` sample of this note, or `None` when it has
    /// finished. By default [`next`](Voice::next) in the middle.
    fn next_stereo(&mut self, note: &Note, p: &Params) -> Option<[f32; 2]> {
        self.next(note, p).map(|s| [s, s])
    }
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
        /// The parameter's position in the list.
        id: u32,
        /// The new plain value (clamped by the receiver).
        value: f32,
    },
    /// A MIDI controller moves (CC 1 is the mod wheel, 64 the sustain
    /// pedal).
    Controller {
        /// Frame in the block.
        frame: u32,
        /// MIDI channel.
        channel: u8,
        /// Controller number, 0..=127.
        number: u8,
        /// 0..1.
        value: f32,
    },
    /// The pitch wheel moves.
    PitchBend {
        /// Frame in the block.
        frame: u32,
        /// MIDI channel.
        channel: u8,
        /// -1..1; a voice's [`Voice::BEND_RANGE`] says how many semitones
        /// that is.
        value: f32,
    },
    /// Aftertouch: on one note, or on the whole channel.
    Pressure {
        /// Frame in the block.
        frame: u32,
        /// MIDI channel.
        channel: u8,
        /// The note, or `None` for the channel's pressure.
        pitch: Option<u8>,
        /// 0..1.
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

    /// Controller `number` on channel 0 moves to `value` (0..1).
    pub fn controller(frame: u32, number: u8, value: f32) -> Self {
        Event::Controller {
            frame,
            channel: 0,
            number,
            value,
        }
    }

    /// The pitch wheel on channel 0 moves to `value` (-1..1).
    pub fn pitch_bend(frame: u32, value: f32) -> Self {
        Event::PitchBend {
            frame,
            channel: 0,
            value,
        }
    }

    /// A three-byte MIDI message as an event, or `None` for one a processor
    /// does not take (clock, program change, SysEx).
    pub fn from_midi(frame: u32, status: u8, data1: u8, data2: u8) -> Option<Self> {
        let channel = status & 0x0F;
        let (d1, d2) = (data1 & 0x7F, data2 & 0x7F);
        Some(match status & 0xF0 {
            0x90 if d2 > 0 => Event::NoteOn {
                frame,
                pitch: d1,
                velocity: f32::from(d2) / 127.0,
                channel,
            },
            0x80 | 0x90 => Event::NoteOff {
                frame,
                pitch: d1,
                channel,
            },
            0xA0 => Event::Pressure {
                frame,
                channel,
                pitch: Some(d1),
                value: f32::from(d2) / 127.0,
            },
            0xB0 if d1 == 123 => Event::AllNotesOff { frame },
            0xB0 => Event::Controller {
                frame,
                channel,
                number: d1,
                value: f32::from(d2) / 127.0,
            },
            0xD0 => Event::Pressure {
                frame,
                channel,
                pitch: None,
                value: f32::from(d1) / 127.0,
            },
            0xE0 => Event::PitchBend {
                frame,
                channel,
                value: ((i32::from(d2) << 7 | i32::from(d1)) - 8192) as f32 / 8192.0,
            },
            _ => return None,
        })
    }

    /// The event as a three-byte MIDI message, the way back from
    /// [`from_midi`](Self::from_midi), or `None` for [`Event::Param`]. The
    /// last byte of a channel's pressure (status `0xD0`), which has only
    /// two, is 0.
    pub fn to_midi(&self) -> Option<[u8; 3]> {
        let seven = |v: f32| (v.clamp(0.0, 1.0) * 127.0).round() as u8;
        let status = |kind: u8, channel: u8| kind | (channel & 0x0F);
        Some(match *self {
            Event::NoteOn {
                pitch,
                velocity,
                channel,
                ..
            } => {
                // Velocity 0 would end the note.
                let velocity = seven(velocity).max(1);
                [status(0x90, channel), pitch & 0x7F, velocity]
            }
            Event::NoteOff { pitch, channel, .. } => [status(0x80, channel), pitch & 0x7F, 0],
            Event::AllNotesOff { .. } => [0xB0, 123, 0],
            Event::Controller {
                channel,
                number,
                value,
                ..
            } => [status(0xB0, channel), number & 0x7F, seven(value)],
            Event::Pressure {
                channel,
                pitch: Some(pitch),
                value,
                ..
            } => [status(0xA0, channel), pitch & 0x7F, seven(value)],
            Event::Pressure {
                channel,
                pitch: None,
                value,
                ..
            } => [status(0xD0, channel), seven(value), 0],
            Event::PitchBend { channel, value, .. } => {
                let bend = (value.clamp(-1.0, 1.0) * 8192.0).round() as i32 + 8192;
                let bend = bend.min(0x3FFF);
                let (low, high) = ((bend & 0x7F) as u8, (bend >> 7) as u8);
                [status(0xE0, channel), low, high]
            }
            Event::Param { .. } => return None,
        })
    }

    /// The same event at another frame.
    pub(crate) fn at(mut self, to: u32) -> Self {
        match &mut self {
            Event::NoteOn { frame, .. }
            | Event::NoteOff { frame, .. }
            | Event::AllNotesOff { frame }
            | Event::Param { frame, .. }
            | Event::Controller { frame, .. }
            | Event::PitchBend { frame, .. }
            | Event::Pressure { frame, .. } => *frame = to,
        }
        self
    }

    /// Where in the block it happens.
    pub fn frame(&self) -> u32 {
        match *self {
            Event::NoteOn { frame, .. }
            | Event::NoteOff { frame, .. }
            | Event::AllNotesOff { frame }
            | Event::Param { frame, .. }
            | Event::Controller { frame, .. }
            | Event::PitchBend { frame, .. }
            | Event::Pressure { frame, .. } => frame,
        }
    }
}

/// Puts a block's events in frame order: stable (events on one frame keep
/// their order) and allocation-free. A block's events are few and nearly
/// in order already, so this is an insertion sort.
pub fn sort_by_frame(events: &mut [Event]) {
    for i in 1..events.len() {
        let mut j = i;
        while j > 0 && events[j - 1].frame() > events[j].frame() {
            events.swap(j - 1, j);
            j -= 1;
        }
    }
}

/// What a host drives, block by block: a plugin as an object. [`Poly`]
/// implements it for any [`Voice`], [`Fx`](super::Fx) for any
/// [`Effect`](super::Effect), [`NoteFx`](super::NoteFx) for any
/// [`NoteEffect`](super::NoteEffect); a host (a Superb track, a VST3, AU or CLAP
/// wrapper) only ever sees this.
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
    /// (overwriting them, or changing them in place for an effect),
    /// applying `events` at their frames. Never allocates, locks or blocks.
    fn process(&mut self, outputs: &mut [&mut [f32]], events: &[Event]);

    /// How many frames late the output is (a lookahead); hosts delay
    /// everything else to match. None by default.
    fn latency(&self) -> u32 {
        0
    }

    /// How long the output keeps sounding after the input goes silent, in
    /// frames (a reverb's tail). `u32::MAX` for forever. None by default.
    fn tail(&self) -> u32 {
        0
    }

    /// The host's transport for the next block. Hosts call it before each
    /// [`process`](Processor::process) when they know it. Ignored by
    /// default.
    fn transport(&mut self, now: Transport) {
        let _ = now;
    }

    /// The presets the plugin ships with.
    fn presets(&self) -> &'static [Preset] {
        &[]
    }

    /// Whether it sends notes; hosts then offer a note output, and
    /// [`process_notes`](Processor::process_notes) fills it. Any kind of
    /// plugin may: a synth that plays along, a drum trigger. False by
    /// default.
    fn note_output(&self) -> bool {
        false
    }

    /// [`process`](Processor::process), with somewhere to send notes: what
    /// hosts call. `notes` has been started for this block
    /// ([`NoteOutput::start`]). By default it sends none.
    fn process_notes(
        &mut self,
        outputs: &mut [&mut [f32]],
        events: &[Event],
        notes: &mut NoteOutput,
    ) {
        let _ = notes;
        self.process(outputs, events);
    }

    /// The names of the values its editor can show as meters, besides the
    /// output level. None by default.
    fn meters(&self) -> &'static [&'static str] {
        &[]
    }

    /// Where meter `index` of [`meters`](Processor::meters) is now. Read
    /// after each block, on the audio thread: must not allocate.
    fn meter(&self, index: usize) -> f32 {
        let _ = index;
        0.0
    }

    /// Whether it takes a stereo side-chain input; hosts then offer one.
    fn sidechain(&self) -> bool {
        false
    }

    /// The side-chain input for the next [`process`](Processor::process),
    /// when [`sidechain`](Processor::sidechain) is true: up to two planes,
    /// as long as the block. Must not allocate. Ignored by default.
    fn side_input(&mut self, planes: &[&[f32]]) {
        let _ = planes;
    }
}

struct Slot<V> {
    voice: V,
    note: Note,
    /// Order of the note-on, for stealing the oldest.
    age: u64,
    /// Let go while the sustain pedal was down: released when it comes up.
    sustained: bool,
}

/// `N` voices of `V` at once: note allocation, stealing, parameter changes
/// at their frames, pitch bend, the sustain pedal, aftertouch, and the
/// voices' stereo sum at -6 dB, so a few loud voices do not clip. A mono
/// output plane gets the middle of the two.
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

    fn bend_of(&self, channel: u8) -> f32 {
        self.params.midi.pitch_bend(channel) * V::BEND_RANGE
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
                let mut note = Note::new(pitch, velocity, channel).bent(self.bend_of(channel));
                note.pressure = self.params.midi.pressure(channel);
                self.slots[index] = Some(Slot {
                    voice: V::default(),
                    note,
                    age: self.counter,
                    sustained: false,
                });
            }
            Event::NoteOff { pitch, channel, .. } => self.release(pitch, channel),
            Event::AllNotesOff { .. } => {
                for slot in self.slots.iter_mut().flatten() {
                    slot.note.held = false;
                    slot.sustained = false;
                }
            }
            Event::Param { id, value, .. } => {
                if let Some(spec) = V::PARAMS.get(id as usize) {
                    self.params.set(id, spec.clamp(value));
                }
            }
            Event::Controller {
                channel,
                number,
                value,
                ..
            } => {
                let was_down = self.params.midi.sustain(channel);
                self.params.midi.set_cc(channel, number, value);
                if number == 64 && was_down && !self.params.midi.sustain(channel) {
                    for slot in self.slots.iter_mut().flatten() {
                        if slot.sustained && slot.note.channel == channel {
                            slot.sustained = false;
                            slot.note.held = false;
                        }
                    }
                }
            }
            Event::PitchBend { channel, value, .. } => {
                self.params.midi.set_bend(channel, value);
                let semitones = self.bend_of(channel);
                for slot in self.slots.iter_mut().flatten() {
                    if slot.note.channel == channel {
                        slot.note = slot.note.bent(semitones);
                    }
                }
            }
            Event::Pressure {
                channel,
                pitch,
                value,
                ..
            } => {
                if pitch.is_none() {
                    self.params.midi.set_pressure(channel, value);
                }
                for slot in self.slots.iter_mut().flatten() {
                    if slot.note.channel == channel && pitch.is_none_or(|p| p == slot.note.pitch) {
                        slot.note.pressure = value.clamp(0.0, 1.0);
                    }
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
        let pedal = self.params.midi.sustain(channel);
        for slot in self.slots.iter_mut().flatten() {
            if slot.note.pitch == pitch && slot.note.channel == channel && slot.note.held {
                if pedal {
                    slot.sustained = true;
                } else {
                    slot.note.held = false;
                }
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

    fn transport(&mut self, now: Transport) {
        self.params.transport = now;
    }

    fn presets(&self) -> &'static [Preset] {
        V::PRESETS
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
            let (mut left, mut right) = (0.0, 0.0);
            for slot in self.slots.iter_mut() {
                if let Some(s) = slot {
                    match s.voice.next_stereo(&s.note, &self.params) {
                        Some([l, r]) => {
                            left += l;
                            right += r;
                        }
                        None => *slot = None,
                    }
                }
            }
            let (left, right) = (left * 0.5, right * 0.5);
            match &mut *outputs {
                [mono] => {
                    if let Some(x) = mono.get_mut(frame) {
                        *x = (left + right) * 0.5;
                    }
                }
                planes => {
                    for (c, plane) in planes.iter_mut().enumerate() {
                        if let Some(x) = plane.get_mut(frame) {
                            *x = if c % 2 == 0 { left } else { right };
                        }
                    }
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

    #[test]
    fn pitch_bend_moves_held_notes_and_new_ones() {
        let mut poly = Poly::<Dc, 2>::new();
        poly.activate(48_000.0, 64).unwrap();
        render(&mut poly, 1, &[Event::note_on(0, 69, 1.0)]);
        render(&mut poly, 1, &[Event::pitch_bend(0, 1.0)]);
        let note = poly.slots.iter().flatten().next().unwrap().note;
        assert_eq!(note.bend, 2.0);
        assert!((note.hz - 440.0 * 2f32.powf(2.0 / 12.0)).abs() < 0.01);
        render(&mut poly, 1, &[Event::note_on(0, 57, 1.0)]);
        let low = poly
            .slots
            .iter()
            .flatten()
            .find(|s| s.note.pitch == 57)
            .unwrap();
        assert!((low.note.hz - 220.0 * 2f32.powf(2.0 / 12.0)).abs() < 0.01);
    }

    #[test]
    fn the_sustain_pedal_holds_notes_until_it_comes_up() {
        let mut poly = Poly::<Dc, 2>::new();
        poly.activate(48_000.0, 64).unwrap();
        let out = render(
            &mut poly,
            4,
            &[
                Event::note_on(0, 60, 1.0),
                Event::controller(0, 64, 1.0),
                Event::note_off(1, 60),
                Event::controller(3, 64, 0.0),
            ],
        );
        assert_eq!(out, [0.5, 0.5, 0.5, 0.0]);
        assert_eq!(poly.voices(), 0);
        assert!(!poly.values().midi.sustain(0));
    }

    #[test]
    fn midi_bytes_become_events() {
        assert_eq!(
            Event::from_midi(3, 0x91, 60, 127),
            Some(Event::NoteOn {
                frame: 3,
                pitch: 60,
                velocity: 1.0,
                channel: 1
            })
        );
        assert_eq!(
            Event::from_midi(0, 0xE0, 0, 0x40),
            Some(Event::PitchBend {
                frame: 0,
                channel: 0,
                value: 0.0
            })
        );
        assert_eq!(
            Event::from_midi(0, 0xB2, 1, 127),
            Some(Event::Controller {
                frame: 0,
                channel: 2,
                number: 1,
                value: 1.0
            })
        );
        assert_eq!(Event::from_midi(0, 0xF8, 0, 0), None);
    }

    #[test]
    fn events_become_the_midi_they_came_from() {
        for bytes in [
            [0x93, 60, 1],
            [0x83, 60, 0],
            [0xA1, 60, 77],
            [0xBF, 64, 127],
            [0xD2, 99, 0],
            [0xE0, 0, 0],
            [0xE0, 1, 64],
            [0xE5, 127, 127],
            [0xB0, 123, 0],
        ] {
            let event = Event::from_midi(0, bytes[0], bytes[1], bytes[2]).unwrap();
            assert_eq!(event.to_midi(), Some(bytes), "{event:?}");
        }
        assert_eq!(Event::pitch_bend(0, 1.0).to_midi(), Some([0xE0, 127, 127]));
        assert_eq!(Event::note_on(0, 60, 0.001).to_midi(), Some([0x90, 60, 1]));
        assert_eq!(Event::param(0, 0, 1.0).to_midi(), None);
    }

    /// Left only.
    #[derive(Default)]
    struct Left;
    impl Voice for Left {
        fn next_stereo(&mut self, note: &Note, _: &Params) -> Option<[f32; 2]> {
            note.held.then_some([1.0, 0.0])
        }
    }

    #[test]
    fn stereo_voices_reach_both_planes() {
        let mut poly = Poly::<Left, 2>::new();
        poly.activate(48_000.0, 64).unwrap();
        let (mut l, mut r) = (vec![9.0; 2], vec![9.0; 2]);
        poly.process(&mut [&mut l[..], &mut r[..]], &[Event::note_on(0, 60, 1.0)]);
        assert_eq!((l, r), (vec![0.5, 0.5], vec![0.0, 0.0]));
        let mut mono = vec![9.0; 1];
        poly.process(&mut [&mut mono[..]], &[]);
        assert_eq!(mono, [0.25]);
    }

    #[test]
    fn the_transport_reaches_the_voices() {
        let mut poly = Poly::<Dc, 1>::new();
        poly.transport(Transport {
            playing: true,
            tempo: 90.0,
            ..Transport::default()
        });
        assert!(poly.values().transport.playing);
        assert_eq!(poly.values().transport.tempo, 90.0);
    }
}
