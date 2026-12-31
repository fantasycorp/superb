//! Note effects: write a [`NoteEffect`] once, notes in and notes out, and
//! [`NoteFx`] makes it a [`Processor`], so it exports the way an effect or
//! an instrument does.

use crate::audio::{Result, SuperbError};
use crate::plugin::note_output::NoteOutput;
use crate::plugin::param::{check, Param, Params, Preset, Transport};
use crate::plugin::voice::{Event, Info, Kind, Processor};

/// Turns notes into other notes: an arpeggiator, a transposer, a chord
/// memory. Write this; [`NoteFx`] does the rest.
///
/// The block is cut at every incoming event. [`event`](Self::event) hears
/// each one, and [`process`](Self::process) runs the frames up to the next.
/// Both send to a [`NoteOutput`], and every frame they give or get counts
/// from the start of the stretch at hand, which is also where
/// `p.transport` says the song is.
///
/// ```
/// use superb::plugin::*;
///
/// /// Plays a fifth above every note.
/// #[derive(Default)]
/// struct Fifths;
///
/// impl NoteEffect for Fifths {
///     fn event(&mut self, event: Event, _: &Params, out: &mut NoteOutput) {
///         out.send(event);
///         match event {
///             Event::NoteOn { frame, pitch, velocity, channel } => {
///                 out.note_on(frame, pitch + 7, velocity, channel);
///             }
///             Event::NoteOff { frame, pitch, channel } => {
///                 out.note_off(frame, pitch + 7, channel);
///             }
///             _ => {}
///         }
///     }
/// }
///
/// let mut fx = NoteFx::<Fifths>::new();
/// fx.activate(48_000.0, 64)?;
/// let mut notes = NoteOutput::with_capacity(64);
/// notes.start(64);
/// let (mut left, mut right) = (vec![0.0; 64], vec![0.0; 64]);
/// fx.process_notes(&mut [&mut left, &mut right], &[Event::note_on(5, 60, 0.8)], &mut notes);
/// assert_eq!(notes.events(), [Event::note_on(5, 60, 0.8), Event::note_on(5, 67, 0.8)]);
/// # Ok::<(), superb::audio::SuperbError>(())
/// ```
///
/// What is always looked after, whatever you write: every note sent is
/// ended when the host resets or bypasses the plugin, on "all notes off",
/// and if the plugin panics. When the host stops playing, the notes sent
/// from `process` end too; those sent from `event` wait for their key.
pub trait NoteEffect: Default + Send + 'static {
    /// The parameters, read back in this order with `p.values()`. None by
    /// default.
    const PARAMS: &'static [Param] = &[];

    /// Presets the plugin ships with. None by default.
    const PRESETS: &'static [Preset] = &[];

    /// Values the editor can show as meters, by name, such as the step
    /// playing now. None by default.
    const METERS: &'static [&'static str] = &[];

    /// Name, stable id, vendor, kind [`Kind::NoteEffect`]. By default named
    /// after the type ([`Info::of`]).
    fn info() -> Info {
        Info::of::<Self>().kind(Kind::NoteEffect)
    }

    /// Prepares for a sample rate and a largest block. May allocate.
    fn activate(&mut self, _rate: f32, _max_frames: usize) {}

    /// Forgets the keys it was holding and where it was. By default it
    /// starts over as `Default::default()`; write your own when
    /// [`activate`](Self::activate) made something to keep, or when the
    /// default allocates.
    fn reset(&mut self) {
        *self = Self::default();
    }

    /// Where meter `index` of [`METERS`](Self::METERS) is now. Read after
    /// each block, on the audio thread: must not allocate.
    fn meter(&self, index: usize) -> f32 {
        let _ = index;
        0.0
    }

    /// Hears one incoming event: a note, a controller, pitch bend or
    /// pressure. Parameter changes are already in `p`. By default it goes
    /// straight through. Never allocates, locks or blocks.
    fn event(&mut self, event: Event, p: &Params, out: &mut NoteOutput) {
        let _ = p;
        out.send(event);
    }

    /// Runs the `frames` up to the next event: where notes that follow the
    /// clock rather than a key are sent. Does nothing by default. Never
    /// allocates, locks or blocks.
    fn process(&mut self, frames: usize, p: &Params, out: &mut NoteOutput) {
        let _ = (frames, p, out);
    }
}

/// A [`NoteEffect`] as a [`Processor`]. Its audio output is silence.
pub struct NoteFx<E: NoteEffect> {
    effect: E,
    params: Params,
    /// The host's transport at the start of the next block.
    now: Transport,
    was_playing: bool,
}

impl<E: NoteEffect> Default for NoteFx<E> {
    fn default() -> Self {
        Self::new()
    }
}

impl<E: NoteEffect> NoteFx<E> {
    /// The effect with every parameter at its default, at 48 kHz until
    /// [`Processor::activate`].
    pub fn new() -> Self {
        Self {
            effect: E::default(),
            params: Params::new(E::PARAMS, 48_000.0),
            now: Transport::default(),
            was_playing: false,
        }
    }

    /// The effect.
    pub fn effect(&self) -> &E {
        &self.effect
    }

    /// The parameter values the effect sees.
    pub fn values(&self) -> &Params {
        &self.params
    }

    /// Hands over one event, at `at` in the block.
    fn hear(&mut self, event: &Event, at: usize, out: &mut NoteOutput) {
        match *event {
            Event::Param { id, value, .. } => {
                self.set_param(id, value);
                return;
            }
            Event::Controller {
                channel,
                number,
                value,
                ..
            } => self.params.midi.set_cc(channel, number, value),
            Event::PitchBend { channel, value, .. } => self.params.midi.set_bend(channel, value),
            Event::Pressure {
                channel,
                pitch: None,
                value,
                ..
            } => self.params.midi.set_pressure(channel, value),
            _ => {}
        }
        self.params.transport = self.now.after(at, self.params.rate);
        out.stretch(at, true);
        self.effect.event(event.at(0), &self.params, out);
        if let Event::AllNotesOff { .. } = event {
            out.release_all(0);
        }
    }
}

impl<E: NoteEffect> Processor for NoteFx<E> {
    fn info(&self) -> Info {
        E::info()
    }

    fn params(&self) -> &'static [Param] {
        E::PARAMS
    }

    fn activate(&mut self, rate: f32, max_frames: usize) -> Result<()> {
        check(E::PARAMS)?;
        if rate.is_nan() || rate <= 0.0 {
            return Err(SuperbError::InvalidArgument {
                what: "the sample rate must be above 0",
            });
        }
        self.params.rate = rate;
        self.effect.reset();
        self.effect.activate(rate, max_frames);
        Ok(())
    }

    fn reset(&mut self) {
        self.effect.reset();
    }

    fn param(&self, id: u32) -> Option<f32> {
        self.params.get(id)
    }

    fn set_param(&mut self, id: u32, value: f32) -> bool {
        match E::PARAMS.get(id as usize) {
            Some(spec) => self.params.set(id, spec.clamp(value)),
            None => false,
        }
    }

    fn transport(&mut self, now: Transport) {
        self.now = now;
    }

    fn presets(&self) -> &'static [Preset] {
        E::PRESETS
    }

    fn meters(&self) -> &'static [&'static str] {
        E::METERS
    }

    fn meter(&self, index: usize) -> f32 {
        self.effect.meter(index)
    }

    fn note_output(&self) -> bool {
        true
    }

    /// Runs with nowhere to send notes; see
    /// [`process_notes`](Processor::process_notes).
    fn process(&mut self, outputs: &mut [&mut [f32]], events: &[Event]) {
        self.process_notes(outputs, events, &mut NoteOutput::default());
    }

    fn process_notes(
        &mut self,
        outputs: &mut [&mut [f32]],
        events: &[Event],
        notes: &mut NoteOutput,
    ) {
        let frames = outputs.first().map_or(0, |o| o.len());
        for plane in outputs.iter_mut() {
            plane.fill(0.0);
        }
        notes.stretch(0, false);
        if std::mem::replace(&mut self.was_playing, self.now.playing) && !self.now.playing {
            notes.release_own(0);
        }
        let mut at = 0;
        let mut next = 0;
        while at < frames {
            while let Some(event) = events.get(next) {
                if event.frame() as usize > at {
                    break;
                }
                self.hear(event, at, notes);
                next += 1;
            }
            let to = events
                .get(next)
                .map_or(frames, |e| (e.frame() as usize).min(frames));
            self.params.transport = self.now.after(at, self.params.rate);
            notes.stretch(at, false);
            self.effect.process(to - at, &self.params, notes);
            at = to;
        }
        // Events past the block's end land on its last frame.
        for event in events.get(next..).unwrap_or(&[]) {
            self.hear(event, frames.saturating_sub(1), notes);
        }
        notes.stretch(0, false);
        // A host that says nothing before the next block carries on.
        self.now = self.now.after(frames, self.params.rate);
    }
}

/// The note effect the exporters are tested with.
#[cfg(all(
    test,
    any(
        feature = "vst3-export",
        feature = "au-export",
        feature = "clap-export"
    )
))]
pub(crate) mod fixture {
    use super::*;
    use crate::plugin::{Note, NoteGate};

    /// Plays a fifth above each key for a hundred frames, whenever the key
    /// goes up, and lets everything but notes through.
    #[derive(Default)]
    pub(crate) struct Fifths {
        gate: NoteGate,
    }

    impl NoteEffect for Fifths {
        fn event(&mut self, event: Event, _: &Params, out: &mut NoteOutput) {
            match event {
                Event::NoteOn {
                    frame,
                    pitch,
                    velocity,
                    channel,
                } => {
                    let note = Note::new(pitch + 7, velocity, channel);
                    self.gate.play(frame, note, 100.0, out);
                }
                Event::NoteOff { .. } => {}
                _ => {
                    out.send(event);
                }
            }
        }

        fn process(&mut self, frames: usize, _: &Params, out: &mut NoteOutput) {
            self.gate.run(frames, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Notes through, a note of its own on frame 0 of every stretch.
    #[derive(Default)]
    struct Ticks;
    impl NoteEffect for Ticks {
        fn process(&mut self, _: usize, p: &Params, out: &mut NoteOutput) {
            out.note_on(0, 100, (p.transport.beat as f32).clamp(0.1, 1.0), 0);
        }
    }

    fn run(fx: &mut NoteFx<Ticks>, events: &[Event], out: &mut NoteOutput) {
        out.start(48);
        fx.process_notes(&mut [&mut [1.0; 48][..]], events, out);
    }

    #[test]
    fn frames_and_the_song_position_count_from_each_stretch() {
        let mut fx = NoteFx::<Ticks>::new();
        fx.activate(48_000.0, 48).unwrap();
        fx.transport(Transport {
            playing: true,
            tempo: 60_000.0, // a beat is 48 frames
            ..Transport::default()
        });
        let mut out = NoteOutput::with_capacity(64);
        run(&mut fx, &[Event::controller(24, 1, 0.5)], &mut out);
        assert_eq!(
            out.events(),
            [
                Event::note_on(0, 100, 0.1),
                Event::controller(24, 1, 0.5),
                Event::note_off(24, 100),
                Event::note_on(24, 100, 0.5),
            ]
        );
        assert_eq!(fx.values().midi.mod_wheel(0), 0.5);
    }

    #[test]
    fn stopping_ends_what_the_effect_made_up_and_leaves_held_keys() {
        struct Once(bool);
        impl Default for Once {
            fn default() -> Self {
                Once(true)
            }
        }
        impl NoteEffect for Once {
            fn process(&mut self, _: usize, _: &Params, out: &mut NoteOutput) {
                if std::mem::take(&mut self.0) {
                    out.note_on(0, 100, 1.0, 0);
                }
            }
        }
        let mut fx = NoteFx::<Once>::new();
        let mut out = NoteOutput::with_capacity(64);
        let playing = Transport {
            playing: true,
            ..Transport::default()
        };
        fx.transport(playing);
        out.start(16);
        let mut plane = [0.0; 16];
        fx.process_notes(&mut [&mut plane], &[Event::note_on(0, 60, 1.0)], &mut out);
        assert!(out.is_sounding(60, 0) && out.is_sounding(100, 0));
        fx.transport(Transport::default());
        out.start(16);
        fx.process_notes(&mut [&mut plane], &[], &mut out);
        assert_eq!(out.events(), [Event::note_off(0, 100)]);
        assert!(out.is_sounding(60, 0));
        // "All notes off" ends that one too.
        out.start(16);
        fx.process_notes(
            &mut [&mut plane],
            &[Event::AllNotesOff { frame: 3 }],
            &mut out,
        );
        assert_eq!(out.events(), [Event::note_off(3, 60)]);
    }

    #[test]
    fn its_audio_is_silence_and_it_runs_with_nowhere_to_send() {
        let mut fx = NoteFx::<Ticks>::new();
        assert_eq!(fx.info().kind, Kind::NoteEffect);
        assert!(fx.note_output());
        let mut plane = [1.0; 8];
        fx.process(&mut [&mut plane], &[Event::note_on(0, 60, 1.0)]);
        assert_eq!(plane, [0.0; 8]);
    }
}
