# Find a function

Every job the DAW side does for you, and the function that does it.

Each link goes to the reference: signature, arguments, errors and undo. The
[flow pages](daw/index.md) have whole programs. Making a plugin? Start at
[Make a plugin](plugin/index.md) instead.

## Sessions and files

| to | call |
|---|---|
| start a session you will not keep | [`session::new`](daw/session.ref.md) |
| make, open or save one | [`session::create`, `open`, `save`](daw/session.ref.md) |
| bring in an audio file | [`session::import_audio`](daw/session.ref.md), then `clip::add` with what it returns |
| undo or redo | [`session::undo`, `redo`](daw/session.ref.md) |
| set the tempo, change it later on, or glide to another | [`session::tempo`, `tempo_change`](daw/session.ref.md) |
| set the time signature | [`session::meter_change`](daw/session.ref.md) |
| remember mute, solo, arm and the playhead | [`session::state_file`](daw/session.ref.md) |
| find out what went wrong quietly | [`session::warnings`](daw/session.ref.md) |
| know where files go | [`session::layout`](daw/session.ref.md) |

## Tracks and mixing

| to | call |
|---|---|
| add a track (audio, MIDI or bus) | [`track::add`](daw/track.ref.md) |
| set volume or pan, or read the meter | [`track::volume`, `pan`, `peak`](daw/track.ref.md) |
| mute or solo | [`track::mute`, `solo`](daw/track.ref.md) |
| send a track through a bus | [`track::route`](daw/track.ref.md) |
| send a copy to a bus, for a shared reverb | [`send::add`, `level`, `on`](daw/send.ref.md) |
| rename, reorder or colour | [`track::rename`, `move_to`, `color`](daw/track.ref.md) |
| take a track away, and bring it back | [`track::archive`, `restore`](daw/track.ref.md) |
| work on the master | the `track` functions, with `session.memory.master().id()` |

## Clips, notes and markers

| to | call |
|---|---|
| put audio or notes on a track | [`clip::add`](daw/clip.ref.md) |
| write notes as text | [`sequence::notes("C2 . Eb2+G2 -", 0.5)`](daw/clip.md#notes-as-text) |
| move, split or trim | [`clip::move_to`, `split`, `trim`](daw/clip.ref.md) |
| fade, or change the gain | [`clip::fade_in`, `fade_out`, `gain`](daw/clip.ref.md) |
| edit notes | [`clip::add_note`, `change_note`, `remove_note`](daw/clip.ref.md) |
| place by bar or beat | pass `At::bar(5)` or `BeatPosition::new(16.0)` wherever a function takes `at` |
| name a place on the timeline | [`marker::add`, `move_to`, `rename`, `remove`](daw/marker.ref.md) |

## Playing

| to | call |
|---|---|
| play and stop | [`transport::start`, `stop`](daw/transport.ref.md) |
| move the playhead, or read it | [`transport::seek`, `rewind`, `playhead`](daw/transport.ref.md) |
| loop the whole session | [`transport::looping`](daw/transport.ref.md) |
| loop part of it | the same, after [`session::loop_range`](daw/session.ref.md) |
| turn the click on | [`metronome::on`, `level`](daw/metronome.ref.md) |
| hear it through the speakers | [`devices::output`](daw/devices.ref.md) |
| get the audio with no sound card | [`session::steps::render_blocks`](daw/session.md#steps) |

## Instruments, effects and plugins

| to | call |
|---|---|
| choose what plays a MIDI track | [`track::instrument`](daw/track.ref.md) |
| add a compressor, limiter, gate, de-esser or leveler | [`insert::add`, `param`, `bypass`](daw/insert.ref.md) |
| find installed plugins | [`plugins::scan`](daw/plugins.ref.md) |
| use one as an effect | `insert::add` with `Effect::Plugin` ([example](daw/plugins.md#example)) |
| use one as an instrument | `track::instrument` with `Instrument::Plugin` ([example](daw/plugins.md#an-instrument-plugin)) |
| open a plugin's window | [`plugins::create_editor`](daw/plugins.md#open-a-plugins-window) |
| use a sound you wrote | [`plugins::processor`](plugin/sound.md#use-it-in-a-session) |

## MIDI and recording

| to | call |
|---|---|
| play a note from code | [`midi::play_note`, `release_note`](daw/midi.ref.md) |
| connect a keyboard | [`devices::midi_inputs`](daw/devices.ref.md), then [`midi::connect_input`](daw/midi.ref.md) |
| hear a track's input | [`track::monitor`](daw/track.ref.md) |
| record | [`track::arm`](daw/track.ref.md), then [`record::start`, `stop`](daw/record.ref.md) |
| count in first | [`metronome::count_in`](daw/metronome.ref.md) |
| record only part of it | [`record::punch_in`, `punch_out`](daw/record.ref.md) |
| recover after a crash | [`record::unfinished`, `recover`](daw/record.ref.md) |

## Exporting

| to | call |
|---|---|
| bounce a mix to WAV | [`export::bounce`](daw/export.ref.md) |
| bounce each track to its own file | [`export::stems`](daw/export.ref.md) |
| show progress, or cancel | pass a `Progress` ([example](daw/export.md#example)) |

## Making plugins and screens

| to | use |
|---|---|
| make a plugin | [`superb plugin new`](plugin/index.md) |
| write an effect or an instrument | [`plugin::Effect`, `plugin::Voice`](plugin/sound.md) |
| write a plugin that sends notes | [`plugin::NoteEffect`](plugin/sound.md#a-note-effect) |
| export VST3, Audio Unit and CLAP | [`export_plugin!`](plugin/sound.md#an-effect) and [`superb bundle`](cli.md#superb-bundle) |
| make a DAW with a window | [`superb daw new`](quick-start.md#build-a-daw) |
| show a session in React | [`superb::daw::app`, or Tauri](react/run.md) |
| give that app to people | [`superb bundle`](react/run.md#give-it-to-people) |
| show it in another Rust UI | [`superb::daw::state`](react/index.md#another-ui-toolkit) |

## Only in the primitives and the engine

A session does not do these for you yet; call them yourself.

| to | use |
|---|---|
| automate a parameter over time | [`daw::primitives::automation`](daw/primitives/automation.md) |
| measure loudness and true peak | [`audio::analysis::meter`](audio/analysis.md) (`export::stems` measures its files for you) |
| line two recordings up | [`audio::analysis::offset`](audio/analysis.md) |
| find silence | [`audio::analysis::silence`](audio/analysis.md) |
