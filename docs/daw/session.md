# session

Create, open and save a session; tempo, meter and loop range; undo.

## Example

```rust,no_run
use superb::daw::primitives::session::TrackKind;
use superb::audio::transport::{LoopRange, TempoChange};
use superb::audio::{BeatPosition, Result, SampleRate, TimePosition, TimeSignature};
use superb::daw::session::Root;
use superb::daw::{clip, marker, session, track};

fn main() -> Result<()> {
    let rate = SampleRate::HZ_48K;
    let folder = Root::default().folder("My Show");            // ~/superb/My Show/
    let mut session = session::create(&folder, rate, 256)?;

    let vox = track::add(&mut session, "vox", TrackKind::Audio)?;
    let vocal = session::import_audio(&mut session, "/music/vocal.wav", None)?;   // audio/vocal.wav
    clip::add(&mut session, vox, &vocal, TimePosition::ZERO)?;

    session::tempo(&mut session, 100.0)?;
    session::tempo_change(&mut session, BeatPosition::new(16.0), Some(TempoChange::Step(120.0)))?;   // faster from bar 5
    session::tempo_change(&mut session, BeatPosition::new(32.0), Some(TempoChange::Ramp(120.0)))?;   // from bar 9, gliding
    session::tempo_change(&mut session, BeatPosition::new(48.0), Some(TempoChange::Step(90.0)))?;    // down to 90 at bar 13
    session::meter_change(&mut session, 9, Some(TimeSignature::new(6, 8)?))?;     // 6/8 from bar 9
    let range = LoopRange::new(TimePosition::ZERO, TimePosition::from_seconds(8.0, rate))?;
    session::loop_range(&mut session, Some(range))?;

    marker::add(&mut session, "verse", TimePosition::from_seconds(8.0, rate))?;
    session::undo(&mut session)?;                                // the marker is gone
    session::redo(&mut session)?;                                // and back

    let layout = session::layout(&session);
    session::state_file(&mut session, Some(layout.state()))?;   // keep mute, solo, arm, the playhead
    session::save(&mut session)?;

    let mut again = session::open(&folder, 256)?;
    for warning in session::warnings(&mut again) {
        println!("{warning}");                                 // a missing audio file, say
    }
    println!("{}: {} tracks", again.memory.name(), again.memory.track_count());
    Ok(())
}
```

A runnable version: `cargo run --example new_session --features daw`.

## Verbs

| verb | does | undo |
|---|---|---|
| `create(folder, rate, block_size) -> Session` | a new session folder, `memory.json` written at once | — |
| `new() -> Session` | a scratch session in a fresh temp folder, 48 kHz, 256-frame blocks: `create` for a sketch or an example | — |
| `open(folder, block_size) -> Session` | read it back, audio and plugin state included | — |
| `save(session)` | write `memory.json`, any audio not on disk yet, and each plugin's state | — |
| `layout(session) -> Layout` | paths in the folder: `memory()`, `state()`, `audio()`, `plugin_state(insert)`, `bounce(name)`, `stem_set(name)` | — |
| `import_audio(session, file, Option<&Progress>) -> Imported` | decode a file into `audio/<name>.wav`; hand it to `clip::add`. A `Progress` counts its two steps and can cancel it | — |
| `warnings(session) -> Vec<Warning>` | what to tell a person since last asked, oldest first: a missing audio file, unfinished recordings, a plugin that did not load, state that will not be saved | — |
| `state_file(session, Option<path>)` | where mute, solo, arm and the playhead are kept; unset, they are not saved | — |
| `tempo(session, bpm)` | the tempo at the start | drag |
| `tempo_change(session, beat, Option<TempoChange>)` | add or remove a tempo change: `Step(bpm)` holds, `Ramp(bpm)` glides to the next change | one |
| `meter_change(session, bar, Option<TimeSignature>)` | set or remove the meter from a bar | one |
| `loop_range(session, Option<LoopRange>)` | the loop range; `transport::looping` turns it on | drag |
| `undo(session) -> bool` / `redo(session) -> bool` | `false` when there is nothing to do | |

Every signature, argument, error and undo step: [session reference](session.ref.md).

## Steps

`session::steps` is the engine side. The verbs call these; so can you.

| step | does |
|---|---|
| `rebuild(session)` | build a fresh mixer from the memory and swap it into the engine |
| `render_blocks(session, blocks) -> PlanarBuffer` | tick the engine by hand with no sound card and return the audio |
| `build_mixer(&memory, &audio, channels) -> (Mixer, MixerHandles)` | the mixer alone: a strip per track, a node per clip, the live controls keyed by the memory's ids. Stored insert chains are not loaded |
| `publish(&mut EngineHandle, Mixer)` | prepare and hand a mixer to the engine; waits up to `SWAP_WAIT` (250 ms) while a device plays |

`cargo run --example session_steps --features daw` builds a mixer from a `Memory` with no `Session`.

## The folder

```text
~/superb/                 Root::default(); Root::new(path) for anywhere else
  My Show/              Root::folder("My Show"): what create and open take
    memory.json         the edits
    state.json          the state, once state_file names it
    audio/              what clips play: imports and recordings, 32-bit float WAV
    plugins/            each plugin's saved state, <insert id>.state
    bounces/            export::bounce
    stems/<name>/       export::stems, with manifest.json
```

## Notes

* Beats are quarter notes whatever the meter: a 6/8 bar is three beats.
* A ramp is two changes: `TempoChange::Ramp(bpm)` where it begins and any
  change where it arrives. With nothing after it a ramp has nowhere to go
  and holds. Beat zero takes a change too, so a session can begin with a
  ramp; `tempo` then moves where it begins. The click, MIDI clips and
  the grid follow; audio stays where it is.
* The audio a session holds (`session.audio`) is keyed by `AudioKey`, a
  path relative to the folder such as `audio/vocal.wav`. `clip::add`
  takes one, or what `import_audio` returned, or samples; and `&str`,
  `String` and `PathBuf` convert into one. `memory.json` saves it as the
  plain path it always was.
* `import_audio` resamples to the session's rate on the way in. With the
  `files` feature it reads WAV, AIFF, FLAC, ALAC, MP3, AAC, Ogg Vorbis, CAF
  and Matroska; without it, a WAV at the session's rate.
* A missing audio file on `open` leaves its clip silent; nothing fails.
  `warnings` hands it over as `Warning::MissingAudio`.
* A cancelled import (`Progress::cancel`, from any thread) stops with
  `SuperbError::Cancelled` before it writes. The file goes into `audio/`
  through a temporary file, so the folder holds all of it or none.
* `session.memory.revision()` moves at every change. For a view that
  redraws only what changed, `session.memory.revisions()` has a counter
  per area: `session` (name, rate), `tracks` (tracks, routing, sends,
  inserts), `clips`, `markers`, `timeline` (tempo, meter, loop, punch,
  metronome) and `state` (anything `state_file` keeps). Undo and redo move
  the counters of what they change; a state change moves `state` and the
  area it lands in (muting a track moves `tracks` too).
* Undoing a recording is the only thing that deletes a file.
* Warnings go through the `log` facade and are kept as `Warning`s for
  `session::warnings`: audio that did not load, recordings a crash left
  unfinished, a state change with no state file, a plugin that did not
  load, refused its saved state or was left out of a bounce, a recording
  `record::recover` left where it was. Ask on the UI's timer, as for
  `plugins::changes`. The session keeps the last 64 (`WARNINGS_KEPT`);
  when more arrive, `Warning::Dropped` comes first saying how many older
  ones went.
