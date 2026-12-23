# clip

Clips: audio or MIDI on a track. Add, move, split, trim, fade, mute, archive; notes in a MIDI clip.

## Example

```rust
use superb::primitives::buffers::PlanarBuffer;
use superb::primitives::session::{MidiNote, TrackKind};
use superb::primitives::transport::At;
use superb::primitives::{Result, SampleRate, TimeDuration, TimePosition};
use superb::{clip, session, track};

fn main() -> Result<()> {
    let rate = SampleRate::HZ_48K;
    let mut session = session::new()?;   // a scratch folder, 48 kHz
    let vox = track::add(&mut session, "vox", TrackKind::Audio)?;
    let keys = track::add(&mut session, "keys", TrackKind::Midi)?;

    // Audio: samples you made, here one second. A file comes in through
    // session::import_audio, and what that returns goes in the same place.
    let mut audio = PlanarBuffer::new(2, rate.hz() as usize);
    audio.fill(0.2);
    let lead = clip::add(&mut session, vox, audio, TimePosition::ZERO)?;   // as long as the audio

    clip::move_to(&mut session, lead, vox, TimePosition::from_seconds(0.5, rate))?;
    let tail = clip::split(&mut session, lead, TimePosition::from_seconds(1.0, rate))?;   // lead | tail
    clip::trim(&mut session, tail, TimePosition::from_seconds(1.1, rate), TimePosition::from_seconds(1.4, rate))?;
    clip::gain(&mut session, lead, -3.0)?;
    clip::fade_in(&mut session, lead, TimeDuration::from_seconds(0.05, rate))?;
    clip::fade_out(&mut session, tail, TimeDuration::from_seconds(0.2, rate))?;
    clip::mute(&mut session, tail, true)?;          // state, like a track's mute
    clip::rename(&mut session, lead, "verse")?;
    clip::archive(&mut session, tail)?;             // silent, still in the session
    session::undo(&mut session)?;                   // back on the timeline

    // MIDI: notes in beats from the clip start; the clip ends with its last note.
    let c = MidiNote::new(0.0, 1.0, 60);                 // beat, length, note; velocity 100
    let e = MidiNote { velocity: 80, ..MidiNote::new(1.0, 1.0, 64) };
    let chord = clip::add(&mut session, keys, vec![c, e], At::bar(2))?;   // or a TimePosition, a BeatPosition, a Bbt
    clip::add_note(&mut session, chord, MidiNote { beat: 2.0, note: 67, ..c })?;
    clip::change_note(&mut session, chord, e, MidiNote { beat: 1.5, ..e })?;   // nudge it later
    clip::remove_note(&mut session, chord, c)?;

    println!("{} clips", session.memory.clip_count());
    Ok(())
}
```

## Verbs

| verb | does | undo |
|---|---|---|
| `add(session, track, content, at) -> ClipId` | `content`: an audio key (`&str`, `String`, path) or `Vec<MidiNote>`; `at` (here and below): a `TimePosition`, a `BeatPosition`, a `Bbt` or `At::bar(n)`, through the tempo map | one |
| `move_to(session, clip, track, at)` | to a position, on its own track or another | drag |
| `split(session, clip, at) -> ClipId` | the left keeps the id, the right comes back | one |
| `trim(session, clip, start, end)` | move the edges; what is underneath stays put | drag |
| `gain(session, clip, db)` | before the fader | drag |
| `fade_in` / `fade_out(session, clip, length)` | | drag |
| `mute(session, clip, on)` | | state |
| `rename(session, clip, name)` | | merges |
| `archive(session, clip)` / `restore(session, clip)` | off the timeline and back | one |
| `add_note(session, clip, MidiNote)` | a note past the end extends the clip | one |
| `remove_note(session, clip, MidiNote)` | the first note equal to it | one |
| `change_note(session, clip, from, to)` | replace a note | drag |

Every signature, argument, error and undo step: [clip reference](clip.ref.md).

## What a clip plays

`add` takes any of these as `content`:

| you have | pass |
|---|---|
| samples you made, at the session's rate | the `PlanarBuffer` |
| a bounce, to put back on a track | the `PlanarBuffer` `export::bounce` returned |
| a file | what `session::import_audio` returned, or `&` it |
| audio the session already holds | its `AudioKey`, or the key as text |
| notes | a `Vec<MidiNote>` |

Samples are named after the track (`audio/vox.wav`, `audio/vox 2.wav`) and
stay in memory until `session::save` writes the file. Several clips of the
same audio share it when they are given its key; each buffer passed is
audio of its own.

## Notes as text

`superb::sequence` is a small module beside the flows for writing notes as
text. It returns the same `MidiNote`s you would write by hand:

```rust
use superb::prelude::*;
use superb::sequence;

fn main() -> Result<()> {
    let mut session = session::new()?;
    let bass = track::add(&mut session, "bass", TrackKind::Midi)?;
    track::instrument(&mut session, bass, Instrument::Subtractive)?;
    let riff = sequence::notes("C2 . Eb2+G2 - Bb1", 0.5)?;   // half a beat a word
    clip::add(&mut session, bass, riff, TimePosition::ZERO)?;
    Ok(())
}
```

A word is a note (`C4` is middle C), several joined by `+` for a chord,
`.` for a rest, or `-` to hold the step before.

## Notes

* A `MidiNote` has no id: it is its beat, length, pitch, velocity and
  channel. Two identical notes are one note twice.
* `ClipSource::Audio { path, offset }` starts a clip partway into its
  audio; pass it as `content`.
* Both halves of a split keep the name and share the audio.
