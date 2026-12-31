# track

Tracks: add, name, mix, mute, record-arm, route, and choose what plays their notes.

## Example

```rust
use superb::audio::buffers::PlanarBuffer;
use superb::daw::primitives::session::{Input, TrackKind};
use superb::audio::{Result, SampleRate, TimePosition};
use superb::daw::{clip, session, track, transport};

fn main() -> Result<()> {
    let rate = SampleRate::HZ_48K;
    let mut session = session::new()?;   // a scratch folder, 48 kHz
    let vox = track::add(&mut session, "vox", TrackKind::Audio)?;
    let keys = track::add(&mut session, "keys", TrackKind::Midi)?;
    let room = track::add(&mut session, "room", TrackKind::Bus)?;

    let mut tone = PlanarBuffer::new(2, rate.hz() as usize);
    tone.fill(0.25);
    clip::add(&mut session, vox, tone, TimePosition::ZERO)?;

    for db in [-2.0, -4.0, -6.0] {
        track::volume(&mut session, vox, db)?;     // one undo step: moves within half a second merge
    }
    track::pan(&mut session, vox, -0.3)?;          // a little left
    track::route(&mut session, vox, Some(room))?;  // vox → room bus → master
    track::volume(&mut session, room, -3.0)?;

    track::mute(&mut session, keys, true)?;        // state: not an undo step
    track::arm(&mut session, vox, true)?;
    track::input(&mut session, vox, Some(Input::Mono(0)))?;
    track::monitor(&mut session, keys, true)?;     // keys sounds when MIDI arrives
    track::midi_channel(&mut session, keys, Some(0))?;

    transport::start(&mut session)?;
    session::steps::render_blocks(&mut session, 8)?;
    if let Some([l, r]) = track::peak(&session, room) {
        println!("room: L {l:.3} R {r:.3}");
    }

    track::rename(&mut session, vox, "lead vocal")?;
    track::color(&mut session, vox, Some(0xff8800))?;
    track::move_to(&mut session, keys, 0)?;        // first in the list
    track::archive(&mut session, keys)?;           // off the mixer, kept with its clips
    track::restore(&mut session, keys)?;
    Ok(())
}
```

`cargo run --example mix_session --features daw` does the same with the numbers printed.

## Verbs

| verb | does | undo |
|---|---|---|
| `add(session, name, kind) -> TrackId` | `Audio`, `Midi` or `Bus` | one |
| `archive(session, track)` / `restore(session, track)` | off the mixer and back; nothing is deleted | one |
| `rename(session, track, name)` | | merges |
| `color(session, track, Option<0xRRGGBB>)` | | merges |
| `move_to(session, track, index)` | position in the track list, 0 first | one |
| `volume(session, track, db)` | the fader; heard at once | drag |
| `pan(session, track, pan)` | `-1.0` left to `1.0` right | drag |
| `route(session, track, Option<bus>)` | into a bus, or `None` for the master | one |
| `mute` / `solo(session, track, on)` | heard at once | state |
| `arm(session, track, on)` | gets a clip when a recording stops | state |
| `monitor(session, track, on)` | MIDI track: a synth so incoming notes become audio; audio track: the audio input | state |
| `input(session, track, Option<Input>)` | `Input::Mono(ch)`, `Input::Stereo(l, r)`, or `None` for everything captured | state |
| `instrument(session, track, Option<Instrument>)` | MIDI track: what plays its notes (`Instrument::Subtractive`, the built-in synth, or `Instrument::Plugin`, a hosted VST3 / CLAP instrument, loaded here and refused if it does not load); without one, the simple sine synth. A different instrument starts at its defaults; the one replaced is kept, state and all, in the undo step. The same instrument again changes nothing | one |
| `instrument_params(session, track) -> &[Param]` | the built-in instrument's parameters (name, range, unit, default), for a device panel | |
| `instrument_plugin_params(&mut session, track) -> Vec<ParamInfo>` | a plugin instrument's parameters (id, name, plain range, default) | |
| `instrument_param(session, track, n, value)` | parameter `n` (its place in the list; a plugin's parameter id) in plain units, clamped; heard at the next block, saved with the session | drag |
| `instrument_value(session, track, id) -> Option<f32>` | the running value, else the saved one, else the default | |
| `midi_channel(session, track, Option<0..=15>)` | which channel the track listens to; `None` for all | state |
| `peak(session, track) -> Option<[f32; 2]>` | the strip's peak since the last read | |

Every signature, argument, error and undo step: [track reference](track.ref.md).

## Notes

* **A plugin instrument's own window:** `track::instrument_has_editor` says
  whether it has one, and `track::create_instrument_editor` gives you it to
  put in a window of yours, as [plugin](plugins.md#open-a-plugins-window)
  shows for an effect.
* The master is a track: `session.memory.master()`. `volume`, `pan`, `mute`,
  `rename` and `peak` work on it; archive, solo, arm, monitor, input,
  routing and sends are refused.
* Solo silences every other track; buses ignore solo.
* A monitoring MIDI track without an instrument gets `MonoSynthNode`, a
  simple synth for hearing that MIDI arrives; with one, its instrument
  (built-in or plugin) plays the live MIDI.
* Monitoring an audio track needs the input open (`devices::input`).
* Pan law is a live-strip setting, `StripParams::set_pan_law`
  (`session.mixer.strip(track)`): tracks default to constant power, buses
  to balance. It survives a rebuild; it is not saved.
