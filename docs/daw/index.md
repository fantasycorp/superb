# Build a DAW

`superb::daw` is one module per thing you work with (its *flows*), each a set of functions that take a `Session`.

```sh
cargo add superb --features daw
```

`use superb::daw::*;` brings every module below and the types their
functions take. Add the `devices` feature to hear it through a sound card.

| flow | does | page |
|---|---|---|
| `session` | create, open, save; import audio; tempo, meter, loop range; undo | [session](session.md) |
| `track` | add, instrument, fader, pan, mute, solo, arm, monitor, route, meter, archive | [track](track.md) |
| `clip` | audio or MIDI on a track: add, move, split, trim, fade, mute; notes | [clip](clip.md) |
| `marker` | named places on the timeline | [marker](marker.md) |
| `transport` | start, stop, seek, loop; the playhead | [transport](transport.md) |
| `send` | a copy of a track into a bus | [send](send.md) |
| `insert` | effects on a track: compressor, limiter, gate, de-esser, leveler, plugins | [insert](insert.md) |
| `plugins` | other people's CLAP and VST3 plugins: find them, set parameters, open their windows. To make one, see [Make a plugin](../plugin/index.md) | [plugins](plugins.md) |
| `midi` | play notes from code; connect a keyboard | [midi](midi.md) |
| `record` | record onto armed tracks; punch points; recover after a crash | [record](record.md) |
| `metronome` | the click; a count-in | [metronome](metronome.md) |
| `export` | bounce to WAV; a stem set | [export](export.md) |
| `devices` | speakers, inputs, MIDI ports | [devices](devices.md) |

Each page has a whole program, then every function in one line, then the
things that surprise people. Each has a *reference* beside it with every
signature, argument and error. If you know the job but not the function,
use [Find a function](../tasks.md).

## Example

```rust,no_run
use superb::daw::primitives::session::TrackKind;
use superb::audio::{Result, TimePosition};
use superb::daw::{clip, export, session, track, transport};

fn main() -> Result<()> {
    let mut session = session::new()?;   // a scratch folder, 48 kHz

    let vox = track::add(&mut session, "vox", TrackKind::Audio)?;
    let vocal = session::import_audio(&mut session, "/music/vocal.wav", None)?;   // into audio/vocal.wav
    clip::add(&mut session, vox, &vocal, TimePosition::ZERO)?;
    track::volume(&mut session, vox, -6.0)?;

    transport::start(&mut session)?;
    let heard = session::steps::render_blocks(&mut session, 8)?;   // no sound card needed
    println!("peak {:.3}", heard.peak());

    let mix = session::layout(&session).bounce("mix");               // bounces/mix.wav
    export::bounce(&mut session, mix, export::Bounce::default())?;
    session::save(&mut session)?;
    Ok(())
}
```

## How it works

`Session` is a plain struct with public fields. You pass it to functions;
it has no methods to learn beyond its constructors.

```rust,ignore
pub struct Session {
    pub memory: Memory,              // tracks, clips, routing, tempo: what gets saved
    pub history: UndoStack<Memory>,  // every edit goes through here
    pub audio: AudioCache,           // the audio clips play
    pub folder: PathBuf,             // the session folder
    pub engine: EngineHandle,        // the running engine
    pub mixer: MixerHandles,         // live faders and meters
    pub recording: Option<Recording>,
    // ...
}
```

### Edits and state

Everything you change is one or the other.

| | edits | state |
|---|---|---|
| what | adding, moving, renaming, volume, pan, levels, tempo | mute, solo, arm, monitor, input, clip mute, send on/off, bypass, looping, the click, the count-in, the playhead |
| undo | yes | no |
| saved | by `session::save` | only once you name a file with `session::state_file` |

A drag is one undo step: moves of one control within half a second merge.
`session.history.seal()` ends the step at once.

### When you hear it

- Levels and state are heard at the next block.
- A change of shape (a track, a clip, a send, a route) rebuilds the mixer:
  at once while a device plays, otherwise at the next `transport::start`.
  Playback does not stop.
- `transport::start` takes effect at the next block, so
  `transport::state` right after it still says `Stopped`.

### Conventions

- A function that changes something takes `&mut Session` first; one that
  only reads takes `&Session`.
- Tracks, clips, sends and markers are named by id. The function that makes
  one returns its id, and `session.memory.tracks()` lists them.
- Anything that can fail returns `Result`, so `?` works.
- Timeline positions are in samples (`TimePosition`). Notes inside a clip
  are in beats from the clip's start. Where a function takes `at`, you can
  also pass a bar, `At::bar(5)`, or a beat, `BeatPosition::new(16.0)`.

### No sound card needed

`session::steps::render_blocks` runs the engine and returns the audio, so
programs and tests work on any machine. `export::bounce` renders to a file.
The `devices` feature adds real outputs and inputs.

### When a function is not quite right

Every flow function's docs end with **Made of:**, the lower-level calls it
performs in order. Call those yourself and change what you need. They are
in [DAW primitives](../audio/index.md).
