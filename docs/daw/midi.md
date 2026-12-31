# midi

Play notes from code; connect a keyboard.

## Example

```rust
use superb::audio::midi::{MidiChannel, MidiMessage, Pitch, Velocity};
use superb::daw::primitives::session::TrackKind;
use superb::audio::{Result, SampleRate};
use superb::daw::{midi, session, track, transport};

fn main() -> Result<()> {
    let rate = SampleRate::HZ_48K;
    let folder = std::env::temp_dir().join("keys");
    let _ = std::fs::remove_dir_all(&folder);   // create never overwrites a session
    let mut session = session::create(&folder, rate, 128)?;
    let keys = track::add(&mut session, "keys", TrackKind::Midi)?;
    track::monitor(&mut session, keys, true)?;          // synth on the strip so notes are audible
    transport::start(&mut session)?;

    let first = MidiChannel::new(0)?;                   // channel 1 on a keyboard's display
    midi::play_note(&mut session, first, Pitch::MIDDLE_C, Velocity::new(100)?)?;
    for note in [64, 67] {
        midi::play_note(&mut session, first, Pitch::new(note)?, Velocity::new(90)?)?;
    }
    let audio = session::steps::render_blocks(&mut session, 8)?;
    println!("C major, peak {:.3}", audio.peak());

    for note in [60, 64, 67] {
        midi::release_note(&mut session, first, Pitch::new(note)?)?;
    }
    midi::send(&mut session, MidiMessage::control_change(first, 1, 64)?)?;   // any message
    Ok(())
}
```

A hardware keyboard, with the `hardware` feature:

```rust,no_run
use superb::daw::primitives::session::TrackKind;
use superb::audio::{Result, SampleRate};
use superb::daw::{devices, midi, session, track, transport};

fn main() -> Result<()> {
    let folder = std::env::temp_dir().join("keyboard");
    let _ = std::fs::remove_dir_all(&folder);   // create never overwrites a session
    let mut session = session::create(&folder, SampleRate::HZ_48K, 128)?;
    let keys = track::add(&mut session, "keys", TrackKind::Midi)?;
    track::monitor(&mut session, keys, true)?;

    let ports = devices::midi_inputs()?;
    for port in &ports {
        println!("{}: {}", port.id, port.name);
    }
    let Some(port) = ports.first() else { return Ok(()) };
    midi::connect_input(&mut session, &port.id)?;   // its notes play on every monitoring MIDI track
    devices::output(&mut session, None)?;       // the speakers drive the engine
    transport::start(&mut session)?;
    std::thread::sleep(std::time::Duration::from_secs(10));   // play
    midi::disconnect_input(&mut session, &port.id)?;
    Ok(())
}
```

`cargo run --example midi_keys --features daw` runs both.

## Verbs

| verb | does |
|---|---|
| `play_note(session, MidiChannel, Pitch, Velocity)` | queue a note-on for the next block |
| `release_note(session, MidiChannel, Pitch)` | |
| `send(session, MidiMessage)` | queue any message |
| `connect_input(session, &MidiInputId)` | route a port into the engine (feature `midi-io`) |
| `disconnect_input(session, &MidiInputId)` | stop it; its place in the engine is free again |

Every signature, argument, error and undo step: [midi reference](midi.ref.md).

## Notes

* MIDI sounds on every MIDI track that is monitoring, on the channel it
  listens to (`track::midi_channel`, all by default). While a recording
  runs it also lands as notes on every armed MIDI track.
* MIDI clips on the timeline play whether or not a track monitors.
* `MidiChannel::new`, `Pitch::new` and `Velocity::new` check the range
  once, where the value is made (`0..=15`, `0..=127`, `0..=127`); the verbs
  that take them cannot be handed a bad one.
* Hardware notes land at block resolution until the clocks are aligned
  (see ARCHITECTURE.md, "MIDI").
