# Sound

How to write an effect, an instrument or a note effect with `superb::plugin`: parameters, presets, and the code that makes the sound.

## Pick a trait

| you are writing | implement | export |
|---|---|---|
| an effect: audio in, audio out | [`Effect`](#an-effect) | `Fx<MyEffect>` |
| an instrument: notes in, audio out | [`Voice`](#an-instrument), for one note | `Poly<MyVoice, 8>`, for eight at once |
| a note effect: notes in, notes out | [`NoteEffect`](#a-note-effect) | `NoteFx<MyNoteEffect>` |
| something else, block by block | [`Processor`](#anything-else) | your type itself |

What you write runs unchanged in three places: a plugin
(`export_plugin!`), a track in your own session
([below](#use-it-in-a-session)), and a test ([below](#test-it)).

## An effect

`process` receives one slice of samples per channel and changes them in
place.

```rust
use superb::plugin::*;

#[derive(Default)]
pub struct Tremolo {
    phase: f32,
}

impl Effect for Tremolo {
    const PARAMS: &[Param] = &[
        Param::new("Rate", 0.1, 20.0, 5.0).with_unit(Unit::Hz).id("rate"),
        Param::new("Depth", 0.0, 1.0, 0.5).id("depth"),
        Param::choice("Shape", &["Sine", "Square"], 0).id("shape"),
    ];
    const PRESETS: &[Preset] = &[
        Preset::new("Gentle", &[("rate", 3.0), ("depth", 0.3)]),
        Preset::new("Chop", &[("rate", 8.0), ("depth", 1.0), ("shape", 1.0)]),
    ];

    fn info() -> Info {
        Info::effect("Tremolo", "com.acmeaudio.tremolo").vendor("Acme Audio")
    }

    fn process(&mut self, planes: &mut [&mut [f32]], p: &Params) {
        let [rate, depth, shape] = p.values();     // in the order of PARAMS
        let frames = planes.first().map_or(0, |plane| plane.len());
        for i in 0..frames {
            self.phase = (self.phase + rate / p.rate).fract();
            let sine = (self.phase * std::f32::consts::TAU).sin();
            let wave = if shape >= 0.5 { sine.signum() } else { sine };
            let gain = 1.0 - depth * (0.5 + 0.5 * wave);
            for plane in planes.iter_mut() {
                plane[i] *= gain;
            }
        }
    }
}

export_plugin!(Fx<Tremolo>);
```

An effect can also say more about itself. All of these are optional:

| | for |
|---|---|
| `activate(rate, max_frames)` | allocating delay lines and tables, before any sound |
| `reset()` | forgetting held sound |
| `latency()` | how many frames late the output is; hosts line everything else up |
| `tail()` | how many frames it rings on after the input stops, for a reverb |
| `SIDECHAIN` and `process_sidechain` | a second input, such as a kick drum that ducks a bass |
| `METERS` and `meter(index)` | values its editor can [show as meters](#showing-gain-reduction) |

## An instrument

Write one note. `next` returns its next sample, and `None` when the note
has died away. `Poly` runs as many as you ask for and handles note on and
off, voice stealing, sustain, pitch bend and pressure.

```rust
use superb::plugin::*;

#[derive(Default)]
pub struct GlassVoice {
    osc: Saw,
    filter: Lowpass,
    amp: Adsr,
}

impl Voice for GlassVoice {
    const PARAMS: &[Param] = &[
        Param::hz("Cutoff", 1_200.0).id("cutoff"),
        Param::ms("Release", 250.0).id("release"),
    ];

    fn info() -> Info {
        Info::instrument("Glass Keys", "com.acmeaudio.glass_keys").vendor("Acme Audio")
    }

    fn next(&mut self, note: &Note, p: &Params) -> Option<f32> {
        let [cutoff, release] = p.values();
        let saw = self.osc.next(note.hz, p.rate);
        // Attack 5 ms, decay 0 ms, sustain 1.0, then the release.
        let amp = self.amp.next(note.held, 5.0, 0.0, 1.0, release, p.rate)?;
        Some(self.filter.next(saw, cutoff, 0.3, p.rate) * amp * note.velocity)
    }
}

export_plugin!(Poly<GlassVoice, 8>);
```

`Note` has the `pitch`, the frequency in `hz` with pitch bend applied,
`velocity` from 0 to 1, whether it is still `held`, `bend` and `pressure`.
For a stereo voice, write `next_stereo` instead of `next`.

## A note effect

A note effect takes notes and sends notes, such as an arpeggiator. `event`
receives each incoming event at its frame, and `process` runs the frames
between them.

```rust
use superb::plugin::*;

#[derive(Default)]
pub struct Arp {
    held: HeldNotes,
    clock: StepClock,
    gate: NoteGate,
    position: usize,
}

impl NoteEffect for Arp {
    fn info() -> Info {
        Info::note_effect("Arp", "com.acmeaudio.arp").vendor("Acme Audio")
    }

    fn event(&mut self, event: Event, _p: &Params, out: &mut NoteOutput) {
        if !self.held.hear(&event) {
            out.send(event); // not a key: the mod wheel, pitch bend
        }
    }

    fn process(&mut self, frames: usize, p: &Params, out: &mut NoteOutput) {
        for step in self.clock.steps(0.25, frames, p) { // sixteenths
            let keys = self.held.sorted();
            if !keys.is_empty() {
                let note = keys[self.position % keys.len()];
                self.gate.play(step.frame, note, step.frames * 0.5, out);
                self.position += 1;
            }
        }
        self.gate.run(frames, out);
    }
}

export_plugin!(NoteFx<Arp>);
```

| part | what it does |
|---|---|
| `HeldNotes` | the keys that are down, in the order played (`played`) and from low to high (`sorted`) |
| `StepClock` | the steps in this stretch of the block, on the DAW's own grid while it plays, through tempo changes, seeks and loops; it runs on by itself while the DAW is stopped |
| `NoteGate` | plays a note for a number of frames and ends it on time, however many blocks later |
| `NoteOutput` | where the notes go: note-ons, note-offs, controllers, pitch bend and pressure, each at its frame |

No note is left hanging. `NoteOutput` keeps track of what is sounding and
always has room for its note-offs. Everything ends when the DAW resets the
plugin, bypasses the Audio Unit or sends "all notes off", or when the plugin
panics. When the DAW stops, the notes sent from `process` end; those sent
from `event` wait for their key.

Where DAWs put one:

| format | place |
|---|---|
| Audio Unit | a MIDI effect (`aumi`), in Logic's MIDI FX slot |
| CLAP | a note effect, with a note input, a note output and no audio |
| VST3 | an instrument with a silent output, as VST3 has no such category: put it on its own track and send that track's MIDI to the instrument that should play |

In Ableton Live, which loads the VST3, go to the instrument's track and set
**MIDI From** to the note effect's track, then set the list under it to the
plugin's name. Live starts that list on "Post FX", which sends the notes that
went into the plugin, so the instrument plays the chord and not the arpeggio.
Arm the instrument's track, or set its Monitor to In.

A note effect cannot be used in a Superb session
([not built yet](../../DESIGN.md)). An instrument or an effect can send notes too:
implement `Processor`'s `note_output` and `process_notes`.
[`arpeggiator`](../../examples/plugins/arpeggiator/src/lib.rs) is a whole
plugin.

## Parameters

Values are in the unit a person reads, never 0 to 1 behind the scenes.

| write | gives |
|---|---|
| `Param::db("Drive", 12.0)` | decibels, -60 to 12 |
| `Param::hz("Cutoff", 1_200.0)` | a frequency, 20 Hz to 20 kHz, on a log scale |
| `Param::ms("Release", 250.0)` | a time, 0 to 5000 ms |
| `Param::new("Mix", 0.0, 1.0, 0.5)` | a plain number: lowest, highest, default |
| `Param::toggle("Hiss", false)` | a switch: 0 or 1 |
| `Param::choice("Shape", &["Sine", "Square"], 0)` | a list: the value is the place in it |
| `Param::int("Voices", 1, 8, 4)` | a whole number |
| `.range(0.0, 36.0)` | another range for any of them |
| `.with_unit(Unit::Hz)` | another unit |
| `.id("drive")` | a permanent name |

**Always give a parameter an `.id`.** DAWs save automation and projects by
it. With one, you can rename and reorder parameters later; without one,
renaming a parameter breaks projects made with the old name.

**Glide loud changes.** Automation can make a value jump, and a jump in
volume clicks. `Smooth` fixes that:
`self.gain.next(target, 20.0, p.rate)` moves to `target` over 20 ms.

## Presets

`Preset::new("Warm", &[("drive", 6.0)])` names values by parameter id.
Parameters it leaves out go to their defaults. DAWs list them as factory
presets, and `<Presets />` shows them in an editor.

## What `p` knows

| | |
|---|---|
| `p.values()` | every parameter, in order |
| `p.rate` | the sample rate |
| `p.transport` | the DAW's tempo, position, bar, time signature, loop, and whether it is playing |
| `p.transport.frames_per_beat(p.rate)` | the length of a beat, for a delay in time with the song |
| `p.midi.mod_wheel(channel)` | the mod wheel; `cc`, `sustain`, `pitch_bend` and `pressure` too |

## Ready-made parts

`Saw`, `Lowpass`, `Adsr` and `Smooth` are the pieces used above.
`Subtractive` is a whole synth. `Compressor`, `Limiter`, `Gate`, `DeEsser`
and `Leveler` are the effects the mixer uses, as `Effect`s you can build
on.

## Building a compressor or a limiter

`superb::plugin` has the parts dynamics processors are made of, the same ones
Superb's own compressor and limiter run. Use them as they are and write only
what makes yours different.

| part | what it does |
|---|---|
| `Detector` | hears how loud all the channels are together, as `Level::Peak` or `Level::Rms` |
| `GainCurve` | threshold, ratio and knee: how many dB to take off, for a compressor (`compress`) or a gate (`expand`) |
| `Ballistics` | attack and release: how fast the gain follows |
| `Lookahead` | delays the audio so the gain is down before a peak arrives; reports its latency |
| `TruePeakMeter` | hears the peaks between samples |
| `Highpass`, `Bandpass` | choose what the detector listens to: ignore the bass, or hear only an "s" |
| `DryWet` | blends the original back in, lined up with a late wet side |

The heart of a compressor, for each frame `i`:

```rust,ignore
let level = self.detector.next(planes.iter().map(|plane| plane[i]), Level::Peak, release, p.rate);
let reduction = self.gain.next(curve.compress(level), attack, release, p.rate);
let gain = db_to_linear(makeup - reduction);
planes.iter_mut().for_each(|plane| plane[i] *= gain);
```

To key it from a side chain, set `Effect::SIDECHAIN` and give the detector
the side chain's samples. [`compressor`](../../examples/plugins/compressor/src/lib.rs) is a whole plugin
made this way, and the docs of `Lookahead` have a whole limiter.

## Showing gain reduction

An effect names the values its editor can show as meters, and says where
each one is after every block:

```rust,ignore
const METERS: &[&str] = &["reduction"];

fn meter(&self, _index: usize) -> f32 {
    self.gain.value()  // dB, from Ballistics
}
```

`superb` writes them into `params.gen.ts` beside the parameters, and
`<Meter>` draws one natively, with no React render per frame:

```tsx
import { meters, params } from "./params.gen";

<Meter meter={meters.reduction} max={20} from="top" className="w-3 h-36" />
```

Any number works: an envelope, an LFO, an input level. A meter shows the
value as of the plugin's last block, and rests at 0 when the host stops
running the plugin or bypasses the Audio Unit.

## Name and codes

`Info` is what DAWs know the plugin by:

```rust
use superb::plugin::*;

let info = Info::effect("Tape Drive", "com.acmeaudio.tape_drive")
    .vendor("Acme Audio")
    .version("1.0.0")
    .au(*b"Acme", *b"tpdr");
```

`.au` sets the two four-letter codes Logic and GarageBand use. Choose a
maker's code nobody else has, with at least one capital letter. Never
change the id or the codes after a release: saved projects would lose the
plugin.

## Use it in a session

`plugins::processor` puts what you wrote on a track, with no bundle and no
plugin folder. Its parameters, automation and state work like any
plugin's.

```rust
use superb::plugin::*;
use superb::daw::*;

#[derive(Default)]
struct Half;

impl superb::plugin::Effect for Half {
    fn info() -> Info {
        Info::effect("Half", "com.acmeaudio.half")
    }
    fn process(&mut self, planes: &mut [&mut [f32]], _p: &Params) {
        for plane in planes.iter_mut() {
            for sample in plane.iter_mut() {
                *sample *= 0.5;
            }
        }
    }
}

fn main() -> Result<()> {
    let mut session = session::new()?;
    let vox = track::add(&mut session, "Vox", TrackKind::Audio)?;
    insert::add(&mut session, vox, plugins::processor::<Fx<Half>>().into())?;
    Ok(())
}
```

An instrument goes on a MIDI track:
`track::instrument(&mut session, keys, Instrument::Plugin(plugins::processor::<Poly<GlassVoice, 8>>()))?`.

## Test it

A processor is plain Rust, so a test can play it and look at the samples:

```rust
use superb::plugin::*;

let mut synth = Poly::<SubtractiveVoice, 8>::new();
synth.activate(48_000.0, 512)?;

let (mut left, mut right) = (vec![0.0; 512], vec![0.0; 512]);
synth.process(&mut [&mut left, &mut right], &[Event::note_on(0, 60, 0.8)]);
assert!(left.iter().any(|s| s.abs() > 0.01), "a note makes sound");
# Ok::<(), superb::audio::SuperbError>(())
```

## Anything else

`Processor` is the trait underneath them all. You receive each block's samples
and its events (notes, parameter changes, controllers), each with the
frame it lands on, and do everything yourself. See
[`Processor` on docs.rs](https://docs.rs/superb/latest/superb/dsp/trait.Processor.html).

## Rules for `process` and `next`

They run on the audio thread, with a deadline every few milliseconds.

- **Do not** allocate, lock, read files or print. Get memory in `activate`.
- **Do** keep state in your struct; `#[derive(Default)]` sets it up.
- If your code panics, the plugin goes silent and its editor says so. The
  DAW keeps running.
